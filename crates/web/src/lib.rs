//! Client web de Synkeus : la partie chiffrement du contrôleur, compilée en
//! WebAssembly pour le navigateur. Le reste (WebSocket, vidéo, souris et
//! clavier) est en JavaScript, dans `crates/server/web/controle.js`.
//!
//! La négociation et les clés sont exactement celles de l'application
//! ([`synkeus_e2e`]) : le serveur relais ne voit pas plus le contenu d'une
//! session ouverte depuis le navigateur.

use synkeus_e2e::{Cipher, ViewerHandshake};
use synkeus_proto::{Handshake, PasswordChallenge};
use wasm_bindgen::prelude::*;

/// Négociation côté contrôleur, de `Start` jusqu'à `Reveal`.
#[wasm_bindgen]
pub struct Negotiation {
    handshake: Option<ViewerHandshake>,
    start: String,
}

#[wasm_bindgen]
impl Negotiation {
    /// `my_id` : numéro de ce navigateur ; `target` : numéro de l'hôte ;
    /// `password` : mot de passe d'accès sans surveillance, s'il y en a un.
    #[wasm_bindgen(constructor)]
    pub fn new(my_id: &str, target: &str, password: Option<String>, name: &str) -> Negotiation {
        let password = password.filter(|p| !p.is_empty());
        let (handshake, mut start) = ViewerHandshake::start(my_id, target, password);
        if let Handshake::Start { name: n, .. } = &mut start {
            *n = synkeus_proto::clean_name(name);
        }
        Negotiation {
            handshake: Some(handshake),
            start: serde_json::to_string(&start).expect("sérialisable"),
        }
    }

    /// Message `Start` (JSON d'un `Handshake`), à envoyer après `connect_request`.
    #[wasm_bindgen(getter)]
    pub fn start(&self) -> String {
        self.start.clone()
    }

    /// Le contrôleur a-t-il demandé l'accès sans surveillance ?
    #[wasm_bindgen(getter, js_name = wantsPassword)]
    pub fn wants_password(&self) -> bool {
        self.handshake.as_ref().is_some_and(ViewerHandshake::wants_password)
    }

    /// Termine la négociation avec la réponse de l'hôte (JSON d'un
    /// `Handshake::Reply`). Avec un mot de passe, le calcul Argon2 prend
    /// une à deux secondes.
    pub fn finish(&mut self, reply: &str) -> Result<Session, JsError> {
        let Handshake::Reply { public, password, name } = serde_json::from_str::<Handshake>(reply)? else {
            return Err(JsError::new("réponse de l'hôte attendue"));
        };
        let handshake = self
            .handshake
            .take()
            .ok_or_else(|| JsError::new("négociation déjà terminée"))?;
        let challenge: Option<&PasswordChallenge> = password.as_ref();
        let (established, reveal) = handshake
            .finish(&public, challenge)
            .map_err(|e| JsError::new(&format!("{e:#}")))?;
        Ok(Session {
            cipher: established.cipher,
            sas: established.sas,
            password: established.password,
            reveal: serde_json::to_string(&reveal).expect("sérialisable"),
            peer_name: synkeus_proto::clean_name(&name),
        })
    }
}

/// Clés d'une session établie.
#[wasm_bindgen]
pub struct Session {
    cipher: Cipher,
    sas: String,
    password: bool,
    reveal: String,
    peer_name: String,
}

#[wasm_bindgen]
impl Session {
    /// Code de sécurité à comparer avec la personne : « 123 456 ».
    #[wasm_bindgen(getter)]
    pub fn sas(&self) -> String {
        self.sas.clone()
    }

    /// L'échange a été authentifié par le mot de passe d'accès sans surveillance.
    #[wasm_bindgen(getter)]
    pub fn password(&self) -> bool {
        self.password
    }

    /// Message `Reveal` (JSON d'un `Handshake`) à envoyer à l'hôte.
    #[wasm_bindgen(getter)]
    pub fn reveal(&self) -> String {
        self.reveal.clone()
    }

    /// Nom que l'hôte se donne (indicatif seulement).
    #[wasm_bindgen(getter, js_name = peerName)]
    pub fn peer_name(&self) -> String {
        self.peer_name.clone()
    }

    /// Scelle un `PeerMsg` (JSON) : texte base64 pour `PeerEnvelope::Sealed`.
    #[wasm_bindgen(js_name = sealText)]
    pub fn seal_text(&mut self, json: &str) -> String {
        self.cipher.seal_text(json.as_bytes())
    }

    /// Ouvre un `PeerEnvelope::Sealed` ; `undefined` s'il est altéré ou rejoué.
    #[wasm_bindgen(js_name = openText)]
    pub fn open_text(&mut self, sealed: &str) -> Option<String> {
        String::from_utf8(self.cipher.open_text(sealed)?).ok()
    }

    /// Scelle un message binaire `[type][contenu]`.
    #[wasm_bindgen(js_name = sealBinary)]
    pub fn seal_binary(&mut self, msg: &[u8]) -> Vec<u8> {
        self.cipher.seal_binary(msg)
    }

    /// Ouvre un message binaire ; `undefined` s'il est altéré ou rejoué.
    #[wasm_bindgen(js_name = openBinary)]
    pub fn open_binary(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.cipher.open_binary(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synkeus_e2e::HostHandshake;

    /// Le navigateur et l'application négocient les mêmes clés.
    #[test]
    fn negotiation_with_host() {
        let mut web = Negotiation::new("111111", "222222", None, "Navigateur");
        let Handshake::Start { commit, password, name } = serde_json::from_str(&web.start()).unwrap() else {
            panic!("Start attendu")
        };
        assert_eq!(name, "Navigateur");
        let (host, reply) = HostHandshake::reply("111111", "222222", &commit, password, None).unwrap();
        let mut session = web.finish(&serde_json::to_string(&reply).unwrap()).unwrap();
        let Handshake::Reveal { public, pake, confirm } = serde_json::from_str(&session.reveal()).unwrap() else {
            panic!("Reveal attendu")
        };
        let mut est = host.finish(&public, pake.as_deref(), &confirm).unwrap();
        assert_eq!(est.sas, session.sas());

        let sealed = session.seal_text(r#"{"type":"key_frame_request"}"#);
        assert_eq!(
            est.cipher.open_text(&sealed).unwrap(),
            br#"{"type":"key_frame_request"}"#
        );
        let frame = est.cipher.seal_binary(&[5, 1, 0, 0, 0, 0, 9, 9]);
        assert_eq!(session.open_binary(&frame).unwrap(), [5, 1, 0, 0, 0, 0, 9, 9]);
        assert!(session.open_binary(&frame).is_none(), "rejeu refusé");
    }
}
