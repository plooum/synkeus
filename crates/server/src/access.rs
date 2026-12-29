//! Mots de passe des clients : un par client ou par groupe de clients, créés
//! depuis le tableau de bord. Le serveur n'en garde qu'une empreinte Argon2id ;
//! un mot de passe n'est montré qu'à sa création. Le mot de passe du fichier
//! de configuration (`password`) reste accepté à côté.
//!
//! Aucun de ces mots de passe n'ouvre le tableau de bord, réservé au mot de
//! passe d'administration.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use synkeus_proto::password;

use crate::secret::Secret;

/// Nom affiché pour le mot de passe du fichier de configuration.
pub const CONFIG_NAME: &str = "Fichier de configuration";
pub const MIN_LEN: usize = 8;
pub const MAX_LEN: usize = 128;
const MAX_NAME: usize = 64;
/// Lettres et chiffres sans ambiguïté à la lecture (ni l/1, ni o/0).
const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
/// La date de dernière utilisation n'est réécrite sur le disque qu'au-delà de ce délai.
const LAST_USED_STEP: u64 = 600;

#[derive(Serialize, Deserialize, Default)]
struct Stored {
    passwords: Vec<Entry>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    id: String,
    name: String,
    /// Sel, en hexadécimal. Commun aux empreintes Argon2id : vérifier un mot de
    /// passe ne demande qu'un calcul, quel que soit leur nombre.
    salt: String,
    /// Empreinte (voir [`Secret`]). En hexadécimal (0.7.0) : SHA-256 du sel
    /// suivi du mot de passe, remplacé à la première utilisation.
    hash: String,
    created: u64,
    #[serde(default)]
    last_used: Option<u64>,
}

/// Ce que le tableau de bord montre d'un mot de passe (jamais le mot de passe).
#[derive(Debug, Clone, Serialize)]
pub struct EntryView {
    pub id: String,
    pub nom: String,
    pub cree: u64,
    pub dernier_usage: Option<u64>,
}

/// Mot de passe avec lequel un client s'est connecté.
#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    /// Mot de passe créé depuis le tableau de bord (`None` : fichier de
    /// configuration, serveur ouvert ou administrateur).
    pub id: Option<String>,
    pub name: String,
    /// Sel à transmettre au client (voir `password_salt` dans `Welcome`).
    pub salt: Option<String>,
}

pub struct ClientPasswords {
    path: PathBuf,
    /// `password` du fichier de configuration.
    config: Option<Secret>,
    /// Mot de passe d'administration, refusé comme mot de passe client.
    admin: Option<Secret>,
    /// Sel des empreintes tant qu'aucune n'est enregistrée.
    new_salt: [u8; 16],
    stored: Mutex<Stored>,
}

impl ClientPasswords {
    pub fn load(path: &Path, config: Option<Secret>, admin: Option<Secret>) -> Result<Self> {
        let stored = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).with_context(|| format!("fichier {} illisible", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Stored::default(),
            Err(e) => return Err(e).with_context(|| format!("lecture de {}", path.display())),
        };
        Ok(Self {
            path: path.to_path_buf(),
            config,
            admin,
            new_salt: rand::rng().random(),
            stored: Mutex::new(stored),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Stored> {
        self.stored.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sans aucun mot de passe, n'importe quel client peut se connecter.
    pub fn is_open(&self) -> bool {
        self.config.is_none() && self.lock().passwords.is_empty()
    }

    pub fn has_config_password(&self) -> bool {
        self.config.is_some()
    }

    pub fn count(&self) -> usize {
        self.lock().passwords.len()
    }

    /// Mot de passe correspondant à `given` (le mot de passe, ou la clé qui en
    /// est tirée), ou `None` s'il est refusé. Calcul Argon2 : à appeler par
    /// [`crate::secret::run`].
    pub fn check(&self, given: &str) -> Option<Grant> {
        if self.is_open() {
            return Some(Grant {
                id: None,
                name: String::new(),
                salt: Some(String::new()),
            });
        }
        if given.is_empty() {
            return None;
        }
        let sent_key = password::parse_key(given);
        let salt = self.salt();
        let key = match sent_key {
            Some(key) => key,
            None => password::derive(given, &salt)?,
        };
        let mut st = self.lock();
        let found = st.passwords.iter_mut().find(|e| match e.secret() {
            Some(secret) => secret.verify_key(&key),
            None => sent_key.is_none() && e.matches_old(given),
        });
        if let Some(entry) = found {
            let now = now();
            let old = entry.secret().is_none();
            if old {
                entry.set(&Secret::with_salt(given, salt).ok()?);
            }
            let grant = Grant {
                id: Some(entry.id.clone()),
                name: entry.name.clone(),
                salt: Some(entry.salt.clone()),
            };
            if old || entry.last_used.is_none_or(|t| now.saturating_sub(t) >= LAST_USED_STEP) {
                entry.last_used = Some(now);
                self.save(&st);
            }
            return Some(grant);
        }
        drop(st);
        let config = self.config.as_ref()?;
        let ok = match sent_key {
            Some(key) => config.verify_key(&key),
            None => config.verify(given),
        };
        ok.then(|| Grant {
            id: None,
            name: CONFIG_NAME.into(),
            salt: config.saved.then(|| hex::encode(config.salt())),
        })
    }

    /// Sel commun aux mots de passe créés ici.
    fn salt(&self) -> [u8; 16] {
        let st = self.lock();
        let used = st.passwords.iter().find_map(Entry::secret);
        used.map_or(self.new_salt, |s| s.salt())
    }

    pub fn list(&self) -> Vec<EntryView> {
        self.lock().passwords.iter().map(Entry::view).collect()
    }

    /// Crée un mot de passe ; sans `password`, il est généré. Renvoie aussi le
    /// mot de passe en clair, montré une seule fois.
    pub fn create(&self, name: &str, password: Option<&str>) -> Result<(EntryView, String), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("donnez un nom à ce mot de passe".into());
        }
        if name.chars().count() > MAX_NAME {
            return Err(format!("le nom ne doit pas dépasser {MAX_NAME} caractères"));
        }
        let password = match password.filter(|p| !p.is_empty()) {
            Some(p) => p.to_string(),
            None => generate(),
        };
        let len = password.chars().count();
        if len < MIN_LEN {
            return Err(format!("le mot de passe doit contenir au moins {MIN_LEN} caractères"));
        }
        if len > MAX_LEN {
            return Err(format!("le mot de passe ne doit pas dépasser {MAX_LEN} caractères"));
        }
        if self.admin.as_ref().is_some_and(|a| a.verify(&password)) {
            return Err("ce mot de passe est celui de l'administration : choisissez-en un autre".into());
        }
        if self.config.as_ref().is_some_and(|c| c.verify(&password)) {
            return Err("ce mot de passe est déjà celui du fichier de configuration".into());
        }
        let salt = self.salt();
        let key = password::derive(&password, &salt).ok_or("calcul de l'empreinte impossible")?;
        let secret = Secret::with_salt(&password, salt).map_err(|e| e.to_string())?;
        let mut st = self.lock();
        if st.passwords.iter().any(|e| e.name.eq_ignore_ascii_case(name)) {
            return Err(format!("un mot de passe s'appelle déjà « {name} »"));
        }
        let taken = |e: &Entry| {
            e.secret()
                .map_or_else(|| e.matches_old(&password), |s| s.verify_key(&key))
        };
        if st.passwords.iter().any(taken) {
            return Err("ce mot de passe est déjà utilisé : choisissez-en un autre".into());
        }
        let entry = Entry {
            id: hex::encode(rand::rng().random::<[u8; 8]>()),
            name: name.to_string(),
            salt: hex::encode(salt),
            hash: secret.to_string(),
            created: now(),
            last_used: None,
        };
        let view = entry.view();
        st.passwords.push(entry);
        self.save(&st);
        Ok((view, password))
    }

    /// Supprime un mot de passe ; renvoie son nom s'il existait.
    pub fn remove(&self, id: &str) -> Option<String> {
        let mut st = self.lock();
        let pos = st.passwords.iter().position(|e| e.id == id)?;
        let removed = st.passwords.remove(pos);
        self.save(&st);
        Some(removed.name)
    }

    fn save(&self, st: &Stored) {
        let write = || -> Result<()> {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = self.path.with_extension("json.tmp");
            write_private(&tmp, &serde_json::to_vec_pretty(st)?)?;
            std::fs::rename(&tmp, &self.path)?;
            Ok(())
        };
        if let Err(e) = write() {
            tracing::error!("impossible d'enregistrer les mots de passe : {e:#}");
        }
    }
}

impl Entry {
    /// Empreinte actuelle, ou `None` pour celle de la 0.7.0.
    fn secret(&self) -> Option<Secret> {
        Secret::parse(&self.hash)
    }

    fn set(&mut self, secret: &Secret) {
        self.salt = hex::encode(secret.salt());
        self.hash = secret.to_string();
    }

    /// Empreinte SHA-256 de la 0.7.0.
    fn matches_old(&self, given: &str) -> bool {
        let Ok(expected) = hex::decode(&self.hash) else {
            return false;
        };
        let actual = Sha256::new()
            .chain_update(self.salt.as_bytes())
            .chain_update(given.as_bytes())
            .finalize();
        expected.len() == actual.len() && constant_time_eq(&expected, &actual)
    }

    fn view(&self) -> EntryView {
        EntryView {
            id: self.id.clone(),
            nom: self.name.clone(),
            cree: self.created,
            dernier_usage: self.last_used,
        }
    }
}

/// Écrit un fichier lisible par son seul propriétaire.
pub fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(data)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Quatre groupes de quatre caractères, par exemple `k7mq-x3fa-29tn-pwe4`
/// (79 bits d'entropie), faciles à dicter.
pub fn generate() -> String {
    let mut rng = rand::rng();
    (0..4)
        .map(|_| {
            (0..4)
                .map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("-")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "synkeus-acces-{name}-{}/mots-de-passe.json",
            std::process::id()
        ))
    }

    fn secret(p: &str) -> Option<Secret> {
        Some(Secret::hash(p).unwrap())
    }

    /// Empreintes SHA-256 de la 0.7.0 : acceptées, puis remplacées.
    #[test]
    fn upgrades_old_hashes() {
        let path = temp("ancien");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let entry = |id: &str, password: &str| {
            let hash = hex::encode(Sha256::digest(format!("ab{password}")));
            serde_json::json!({"id": id, "name": id, "salt": "ab", "hash": hash, "created": 1, "last_used": now()})
        };
        let old = serde_json::json!({"passwords": [entry("un", "bureau-2026"), entry("deux", "maison-2026")]});
        std::fs::write(&path, old.to_string()).unwrap();
        let pw = ClientPasswords::load(&path, None, None).unwrap();
        for (id, password) in [("un", "bureau-2026"), ("deux", "maison-2026")] {
            assert!(pw.check("faux").is_none());
            let grant = pw.check(password).unwrap();
            assert_eq!(grant.id.as_deref(), Some(id));
            let key = password::client_key(password, &grant.salt.unwrap()).unwrap();
            assert_eq!(pw.check(&key).unwrap().id.as_deref(), Some(id));
        }
        let saved: Stored = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved.passwords.iter().all(|e| e.secret().is_some()));
        assert_eq!(saved.passwords[0].salt, saved.passwords[1].salt);
        let again = ClientPasswords::load(&path, None, None).unwrap();
        assert!(again.check("bureau-2026").is_some() && again.check("maison-2026").is_some());
        assert!(again.check(&saved.passwords[0].hash).is_none());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn open_until_a_password_exists() {
        let path = temp("ouvert");
        let pw = ClientPasswords::load(&path, None, secret("admin-secret")).unwrap();
        assert!(pw.is_open());
        assert!(pw.check("n'importe quoi").is_some());
        let (view, clear) = pw.create("Famille Martin", None).unwrap();
        assert!(!pw.is_open());
        assert_eq!(clear.len(), 19);
        let grant = pw.check(&clear).unwrap();
        assert_eq!(
            (grant.id.as_ref(), grant.name.as_str()),
            (Some(&view.id), "Famille Martin")
        );
        // Le client garde la clé tirée du mot de passe, et n'envoie plus qu'elle.
        let key = password::client_key(&clear, &grant.salt.unwrap()).unwrap();
        assert_eq!(pw.check(&key).unwrap().id, Some(view.id.clone()));
        let other = password::client_key("n'importe quoi", &hex::encode(pw.salt())).unwrap();
        assert_eq!(pw.check(&other), None);
        assert_eq!(pw.check("n'importe quoi"), None);
        assert_eq!(
            pw.check("admin-secret"),
            None,
            "l'administration n'ouvre pas l'accès client"
        );

        // Rechargé depuis le disque : même mot de passe, toujours valable.
        let again = ClientPasswords::load(&path, None, None).unwrap();
        assert!(again.check(&clear).is_some() && again.check(&key).is_some());
        assert!(again.list()[0].dernier_usage.is_some());
        assert_eq!(again.remove(&view.id).as_deref(), Some("Famille Martin"));
        assert!(again.is_open());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn config_password_and_rules() {
        let path = temp("regles");
        let pw = ClientPasswords::load(&path, secret("fichier-config"), secret("admin-secret")).unwrap();
        assert!(!pw.is_open());
        let grant = pw.check("fichier-config").unwrap();
        assert_eq!(grant.name, CONFIG_NAME);
        assert_eq!(grant.salt, None, "en clair dans le fichier : sel provisoire");
        let saved = Secret::parse(&Secret::hash("fichier-config").unwrap().to_string());
        let pw2 = ClientPasswords::load(&path, saved, None).unwrap();
        let salt = pw2.check("fichier-config").unwrap().salt.unwrap();
        let key = password::client_key("fichier-config", &salt).unwrap();
        assert_eq!(pw2.check(&key).unwrap().name, CONFIG_NAME);
        assert!(pw.create("", None).is_err(), "nom obligatoire");
        assert!(pw.create("Court", Some("abc")).is_err(), "trop court");
        assert!(
            pw.create("Admin", Some("admin-secret")).is_err(),
            "mot de passe d'administration"
        );
        assert!(pw.create("Config", Some("fichier-config")).is_err());
        pw.create("Bureau", Some("bureau-2026")).unwrap();
        assert!(pw.create("bureau", None).is_err(), "nom déjà pris");
        assert!(
            pw.create("Autre", Some("bureau-2026")).is_err(),
            "mot de passe déjà pris"
        );
        assert_eq!(pw.check("bureau-2026").map(|g| g.name), Some("Bureau".into()));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
