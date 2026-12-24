//! Chiffrement de bout en bout entre les deux pairs d'une session.
//!
//! Négociation (relayée par le serveur pendant la demande) :
//!
//! 1. contrôleur → hôte : `Start`, engagement `SHA-256(clé publique)` ;
//! 2. hôte → contrôleur : `Reply`, clé publique de l'hôte et, pour l'accès
//!    sans surveillance, les paramètres Argon2 et la part SPAKE2 de l'hôte ;
//! 3. contrôleur → hôte : `Reveal`, clé publique, part SPAKE2 et preuve.
//!
//! Le secret commun mêle l'échange X25519 et, s'il y a lieu, la clé SPAKE2.
//! L'engagement empêche un serveur malveillant de choisir ses clés pour
//! obtenir le même code de sécurité des deux côtés (6 chiffres affichés aux
//! deux utilisateurs). Avec un mot de passe, SPAKE2 authentifie l'échange :
//! sans le mot de passe, impossible de se placer au milieu, et un essai ne
//! permet de tester qu'un seul mot de passe.
//!
//! Chaque sens a sa clé ChaCha20-Poly1305. Le nonce combine une classe de
//! messages (texte, images, fichiers, qui suivent des files différentes sur
//! le serveur) et un compteur strictement croissant, ce qui interdit le rejeu.

use anyhow::{Context, Result, anyhow, bail, ensure};
use argon2::password_hash::{PasswordHash, PasswordHasher};
use argon2::{Argon2, Params};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::Rng;
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use synkeus_proto::{Handshake, PasswordChallenge, is_droppable};
use x25519_dalek::{PublicKey, StaticSecret};

const LABEL: &[u8] = b"synkeus-e2e-1";
const VIEWER: &[u8] = b"synkeus-viewer";
const HOST: &[u8] = b"synkeus-host";

/// Limites des paramètres Argon2 imposés par l'hôte au contrôleur, pour
/// qu'un hôte malveillant ne puisse pas épuiser sa mémoire.
const MAX_M_COST: u32 = 256 * 1024;
const MAX_T_COST: u32 = 16;
const MAX_P_COST: u32 = 16;

fn b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

fn unb64<const N: usize>(s: &str) -> Result<[u8; N]> {
    B64.decode(s)?.try_into().map_err(|_| anyhow!("longueur inattendue"))
}

/// Journal de la négociation : chaque champ est préfixé par sa longueur.
struct Transcript(Sha256);

impl Transcript {
    fn new(viewer_id: &str, host_id: &str) -> Self {
        let mut t = Self(Sha256::new());
        t.add(LABEL);
        t.add(viewer_id.as_bytes());
        t.add(host_id.as_bytes());
        t
    }

    fn add(&mut self, data: &[u8]) {
        self.0.update((data.len() as u64).to_be_bytes());
        self.0.update(data);
    }

    fn finish(self) -> [u8; 32] {
        self.0.finalize().into()
    }
}

/// Résultat de la négociation.
pub struct Established {
    pub cipher: Cipher,
    /// Code de sécurité à comparer de vive voix : « 123 456 ».
    pub sas: String,
    /// L'échange a été authentifié par le mot de passe d'accès sans surveillance.
    pub password: bool,
}

struct Derived {
    viewer_to_host: [u8; 32],
    host_to_viewer: [u8; 32],
    confirm: [u8; 32],
    sas: String,
}

fn derive(dh: &[u8; 32], pake: Option<&[u8]>, transcript: [u8; 32]) -> Derived {
    let mut ikm = dh.to_vec();
    ikm.extend_from_slice(pake.unwrap_or_default());
    let hk = Hkdf::<Sha256>::new(Some(&transcript), &ikm);
    let mut out = Derived {
        viewer_to_host: [0; 32],
        host_to_viewer: [0; 32],
        confirm: [0; 32],
        sas: String::new(),
    };
    let expand = |info: &[u8], buf: &mut [u8]| hk.expand(info, buf).expect("longueur valide");
    expand(b"viewer->host", &mut out.viewer_to_host);
    expand(b"host->viewer", &mut out.host_to_viewer);
    expand(b"confirm", &mut out.confirm);
    let mut sas = [0u8; 4];
    expand(b"sas", &mut sas);
    let n = u32::from_be_bytes(sas) % 1_000_000;
    out.sas = format!("{:03} {:03}", n / 1000, n % 1000);
    out
}

fn confirm_mac(key: &[u8; 32]) -> Hmac<Sha256> {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("toute longueur convient");
    mac.update(b"viewer-confirm");
    mac
}

fn new_secret() -> (StaticSecret, PublicKey) {
    let bytes: [u8; 32] = rand::rng().random();
    let secret = StaticSecret::from(bytes);
    let public = PublicKey::from(&secret);
    (secret, public)
}

fn dh(secret: &StaticSecret, peer: &[u8; 32]) -> Result<[u8; 32]> {
    let shared = secret.diffie_hellman(&PublicKey::from(*peer));
    ensure!(shared.was_contributory(), "clé publique invalide");
    Ok(shared.to_bytes())
}

// ------------------------------------------------------------------ mot de passe

/// Hôte : clé dérivée du mot de passe (sortie Argon2 de l'empreinte
/// enregistrée) et paramètres à transmettre au contrôleur.
fn host_password_key(phc: &str) -> Result<(Vec<u8>, String)> {
    let hash = PasswordHash::new(phc).map_err(|e| anyhow!("empreinte illisible : {e}"))?;
    let output = hash.hash.context("empreinte sans valeur")?;
    let params = format!(
        "${}$v={}${}${}",
        hash.algorithm,
        hash.version.context("version manquante")?,
        hash.params,
        hash.salt.context("sel manquant")?
    );
    Ok((output.as_bytes().to_vec(), params))
}

/// Contrôleur : même calcul Argon2 que l'hôte, à partir de ses paramètres.
fn viewer_password_key(password: &str, params: &str) -> Result<Vec<u8>> {
    let hash = PasswordHash::new(params).map_err(|e| anyhow!("paramètres illisibles : {e}"))?;
    let p = Params::try_from(&hash).map_err(|e| anyhow!("paramètres invalides : {e}"))?;
    ensure!(
        p.m_cost() <= MAX_M_COST && p.t_cost() <= MAX_T_COST && p.p_cost() <= MAX_P_COST,
        "paramètres Argon2 excessifs"
    );
    let salt = hash.salt.context("sel manquant")?;
    let out = Argon2::default()
        .hash_password_customized(password.as_bytes(), Some(hash.algorithm), hash.version, p, salt)
        .map_err(|e| anyhow!("Argon2 : {e}"))?;
    Ok(out.hash.context("empreinte vide")?.as_bytes().to_vec())
}

// ------------------------------------------------------------------ contrôleur

/// Négociation côté contrôleur, entre `Start` et `Reply`.
pub struct ViewerHandshake {
    secret: StaticSecret,
    public: PublicKey,
    password: Option<String>,
    transcript: Transcript,
}

impl ViewerHandshake {
    pub fn start(viewer_id: &str, host_id: &str, password: Option<String>) -> (Self, Handshake) {
        let (secret, public) = new_secret();
        let commit: [u8; 32] = Sha256::digest(public.as_bytes()).into();
        let mut transcript = Transcript::new(viewer_id, host_id);
        transcript.add(&commit);
        transcript.add(&[password.is_some() as u8]);
        let msg = Handshake::Start {
            commit: b64(&commit),
            password: password.is_some(),
            name: String::new(),
        };
        let hs = Self {
            secret,
            public,
            password,
            transcript,
        };
        (hs, msg)
    }

    pub fn wants_password(&self) -> bool {
        self.password.is_some()
    }

    /// Traite la réponse de l'hôte. Calcul Argon2 : à appeler hors de la
    /// boucle asynchrone. Renvoie le message `Reveal` à envoyer.
    pub fn finish(mut self, public: &str, challenge: Option<&PasswordChallenge>) -> Result<(Established, Handshake)> {
        let host_public: [u8; 32] = unb64(public).context("clé de l'hôte")?;
        self.transcript.add(&host_public);
        let shared = dh(&self.secret, &host_public)?;

        // Un mot de passe saisi doit authentifier l'échange : sans défi, le
        // serveur pourrait répondre à la place de l'hôte.
        ensure!(
            challenge.is_some() || self.password.is_none(),
            "l'appareil distant n'a pas demandé le mot de passe d'accès"
        );
        // Mot de passe : seulement si l'hôte le propose et qu'on en a un.
        let (pake_key, pake_msg) = match (challenge, &self.password) {
            (Some(ch), Some(pw)) => {
                let host_pake = B64.decode(&ch.pake).context("part SPAKE2 de l'hôte")?;
                let w = viewer_password_key(pw, &ch.params)?;
                let (state, msg) =
                    Spake2::<Ed25519Group>::start_a(&Password::new(&w), &Identity::new(VIEWER), &Identity::new(HOST));
                self.transcript.add(ch.params.as_bytes());
                self.transcript.add(&host_pake);
                self.transcript.add(&msg);
                let key = state.finish(&host_pake).map_err(|e| anyhow!("SPAKE2 : {e:?}"))?;
                (Some(key), Some(msg))
            }
            _ => {
                self.transcript.add(b"");
                (None, None)
            }
        };
        self.transcript.add(self.public.as_bytes());
        let d = derive(&shared, pake_key.as_deref(), self.transcript.finish());
        let confirm = confirm_mac(&d.confirm).finalize().into_bytes();
        let reveal = Handshake::Reveal {
            public: b64(self.public.as_bytes()),
            pake: pake_msg.as_deref().map(b64),
            confirm: b64(&confirm),
        };
        let est = Established {
            cipher: Cipher::new(&d.viewer_to_host, &d.host_to_viewer),
            sas: d.sas,
            password: pake_key.is_some(),
        };
        Ok((est, reveal))
    }
}

// ------------------------------------------------------------------ hôte

/// Négociation côté hôte, entre `Reply` et `Reveal`.
pub struct HostHandshake {
    secret: StaticSecret,
    commit: [u8; 32],
    pake: Option<Spake2<Ed25519Group>>,
    transcript: Transcript,
}

impl HostHandshake {
    /// `password_hash` : empreinte de l'accès sans surveillance, si l'hôte
    /// l'autorise pour cette demande.
    pub fn reply(
        viewer_id: &str,
        host_id: &str,
        commit: &str,
        password: bool,
        password_hash: Option<&str>,
    ) -> Result<(Self, Handshake)> {
        let commit: [u8; 32] = unb64(commit).context("engagement")?;
        let (secret, public) = new_secret();
        let mut transcript = Transcript::new(viewer_id, host_id);
        transcript.add(&commit);
        transcript.add(&[password as u8]);
        transcript.add(public.as_bytes());
        let (pake, challenge) = match password_hash.filter(|_| password) {
            Some(phc) => {
                let (w, params) = host_password_key(phc)?;
                let (state, msg) =
                    Spake2::<Ed25519Group>::start_b(&Password::new(&w), &Identity::new(VIEWER), &Identity::new(HOST));
                transcript.add(params.as_bytes());
                transcript.add(&msg);
                (
                    Some(state),
                    Some(PasswordChallenge {
                        params,
                        pake: b64(&msg),
                    }),
                )
            }
            None => {
                transcript.add(b"");
                (None, None)
            }
        };
        let hs = Self {
            secret,
            commit,
            pake,
            transcript,
        };
        let reply = Handshake::Reply {
            public: b64(public.as_bytes()),
            password: challenge,
            name: String::new(),
        };
        Ok((hs, reply))
    }

    pub fn has_password(&self) -> bool {
        self.pake.is_some()
    }

    /// Vérifie le `Reveal` du contrôleur. Une erreur avec un mot de passe
    /// en jeu signifie le plus souvent un mot de passe incorrect.
    pub fn finish(mut self, public: &str, pake: Option<&str>, confirm: &str) -> Result<Established> {
        let viewer_public: [u8; 32] = unb64(public).context("clé du contrôleur")?;
        let commit: [u8; 32] = Sha256::digest(viewer_public).into();
        ensure!(commit == self.commit, "la clé ne correspond pas à l'engagement");
        let pake_key = match (self.pake.take(), pake) {
            (Some(state), Some(msg)) => {
                let msg = B64.decode(msg).context("part SPAKE2 du contrôleur")?;
                self.transcript.add(&msg);
                Some(state.finish(&msg).map_err(|e| anyhow!("SPAKE2 : {e:?}"))?)
            }
            (None, None) => None,
            _ => bail!("négociation incohérente"),
        };
        self.transcript.add(&viewer_public);
        let shared = dh(&self.secret, &viewer_public)?;
        let d = derive(&shared, pake_key.as_deref(), self.transcript.finish());
        let confirm = B64.decode(confirm).context("preuve")?;
        confirm_mac(&d.confirm)
            .verify_slice(&confirm)
            .map_err(|_| anyhow!("preuve invalide"))?;
        Ok(Established {
            cipher: Cipher::new(&d.host_to_viewer, &d.viewer_to_host),
            sas: d.sas,
            password: pake_key.is_some(),
        })
    }
}

// ------------------------------------------------------------------ chiffrement

/// Classes de messages : chacune a son compteur (files distinctes sur le serveur).
#[derive(Clone, Copy)]
enum Class {
    Text = 0,
    Frame = 1,
    Reliable = 2,
}

fn class_of(kind: u8) -> Class {
    if is_droppable(kind) {
        Class::Frame
    } else {
        Class::Reliable
    }
}

/// Clés et compteurs d'une session établie.
pub struct Cipher {
    send: ChaCha20Poly1305,
    recv: ChaCha20Poly1305,
    send_ctr: [u64; 3],
    /// Plus petit compteur encore acceptable, par classe.
    recv_next: [u64; 3],
}

fn nonce(class: Class, ctr: u64) -> Nonce {
    let mut n = [0u8; 12];
    n[0] = class as u8;
    n[4..].copy_from_slice(&ctr.to_be_bytes());
    n.into()
}

impl Cipher {
    fn new(send: &[u8; 32], recv: &[u8; 32]) -> Self {
        Self {
            send: ChaCha20Poly1305::new(Key::from_slice(send)),
            recv: ChaCha20Poly1305::new(Key::from_slice(recv)),
            send_ctr: [0; 3],
            recv_next: [0; 3],
        }
    }

    /// Chiffre `plain` ; sortie `[compteur][chiffré]`, précédée de `prefix`.
    fn seal(&mut self, class: Class, aad: &[u8], prefix: &[u8], plain: &[u8]) -> Vec<u8> {
        let ctr = self.send_ctr[class as usize];
        self.send_ctr[class as usize] += 1;
        let ct = self
            .send
            .encrypt(&nonce(class, ctr), Payload { msg: plain, aad })
            .expect("chiffrement sans échec");
        let mut out = Vec::with_capacity(prefix.len() + 8 + ct.len());
        out.extend_from_slice(prefix);
        out.extend_from_slice(&ctr.to_be_bytes());
        out.extend_from_slice(&ct);
        out
    }

    fn open(&mut self, class: Class, aad: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        let (ctr, ct) = data.split_first_chunk::<8>()?;
        let ctr = u64::from_be_bytes(*ctr);
        if ctr < self.recv_next[class as usize] {
            return None; // rejeu ou message réordonné
        }
        let plain = self.recv.decrypt(&nonce(class, ctr), Payload { msg: ct, aad }).ok()?;
        self.recv_next[class as usize] = ctr + 1;
        Some(plain)
    }

    /// Scelle un message texte (JSON d'un `PeerMsg`) : base64.
    pub fn seal_text(&mut self, json: &[u8]) -> String {
        b64(&self.seal(Class::Text, b"text", &[], json))
    }

    pub fn open_text(&mut self, sealed: &str) -> Option<Vec<u8>> {
        let data = B64.decode(sealed).ok()?;
        self.open(Class::Text, b"text", &data)
    }

    /// Scelle un message binaire `[type][contenu]` : le type reste en clair
    /// (il sert au serveur) mais est authentifié.
    pub fn seal_binary(&mut self, msg: &[u8]) -> Vec<u8> {
        let Some((&kind, body)) = msg.split_first() else {
            return Vec::new();
        };
        self.seal(class_of(kind), &[kind], &[kind], body)
    }

    /// Ouvre un message binaire ; renvoie `[type][contenu]` en clair.
    pub fn open_binary(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        let (&kind, rest) = data.split_first()?;
        let mut plain = self.open(class_of(kind), &[kind], rest)?;
        plain.insert(0, kind);
        Some(plain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synkeus_proto::BIN_FRAME_JPEG;

    fn run(viewer_pw: Option<&str>, host_hash: Option<&str>) -> Result<(Established, Established)> {
        let (vh, start) = ViewerHandshake::start("111", "222", viewer_pw.map(String::from));
        let Handshake::Start { commit, password, .. } = start else {
            unreachable!()
        };
        let (hh, reply) = HostHandshake::reply("111", "222", &commit, password, host_hash)?;
        let Handshake::Reply { public, password, .. } = reply else {
            unreachable!()
        };
        let (v, reveal) = vh.finish(&public, password.as_ref())?;
        let Handshake::Reveal { public, pake, confirm } = reveal else {
            unreachable!()
        };
        let h = hh.finish(&public, pake.as_deref(), &confirm)?;
        Ok((v, h))
    }

    #[test]
    fn handshake_and_cipher() {
        let (mut v, mut h) = run(None, None).unwrap();
        assert!(!v.password && !h.password);
        assert_eq!(v.sas, h.sas);
        assert_eq!(v.sas.len(), 7);

        let sealed = v.cipher.seal_text(br#"{"type":"chat"}"#);
        assert_eq!(h.cipher.open_text(&sealed).unwrap(), br#"{"type":"chat"}"#);
        assert!(h.cipher.open_text(&sealed).is_none(), "rejeu refusé");

        let frame = [&[BIN_FRAME_JPEG][..], b"image"].concat();
        let a = h.cipher.seal_binary(&frame);
        let b = h.cipher.seal_binary(&frame);
        assert_eq!(a[0], BIN_FRAME_JPEG);
        assert!(!a.windows(5).any(|w| w == b"image"), "contenu chiffré");
        // Une image perdue (abandonnée par le serveur) n'empêche pas la suivante.
        assert_eq!(v.cipher.open_binary(&b).unwrap(), frame);
        assert!(v.cipher.open_binary(&a).is_none());

        let mut tampered = h.cipher.seal_binary(&frame);
        tampered[0] = synkeus_proto::BIN_FILE_CHUNK;
        assert!(v.cipher.open_binary(&tampered).is_none(), "type authentifié");
    }

    /// Empreinte Argon2, comme celle de l'accès sans surveillance de l'hôte.
    fn hash_password(password: &str) -> String {
        use argon2::password_hash::SaltString;
        let salt = SaltString::encode_b64(b"sel-de-test-1234").unwrap();
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .unwrap()
            .to_string()
    }

    #[test]
    fn password() {
        let hash = hash_password("correct horse");
        let (v, h) = run(Some("correct horse"), Some(&hash)).unwrap();
        assert!(v.password && h.password);
        assert_eq!(v.sas, h.sas);
        assert!(run(Some("mauvais"), Some(&hash)).is_err());
        // Pas de défi (accès désactivé, ou retiré par le serveur) : abandon.
        assert!(run(Some("correct horse"), None).is_err());
    }

    #[test]
    fn commitment_enforced() {
        let (_vh, start) = ViewerHandshake::start("1", "2", None);
        let Handshake::Start { commit, password, .. } = start else {
            unreachable!()
        };
        let (hh, _) = HostHandshake::reply("1", "2", &commit, password, None).unwrap();
        let (_, other) = new_secret();
        let err = hh.finish(&b64(other.as_bytes()), None, &b64(&[0; 32]));
        assert!(err.is_err());
    }
}
