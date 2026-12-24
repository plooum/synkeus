//! Clé tirée du mot de passe du serveur. Le client l'enregistre et l'envoie
//! à la place du mot de passe ; le serveur n'en garde que l'empreinte
//! SHA-256. Lire le fichier du serveur ne permet donc pas de se connecter,
//! et lire celui du client ne révèle pas le mot de passe.

use argon2::{Algorithm, Argon2, Params, Version};

/// Au-delà, un mot de passe est refusé sans calcul.
pub const MAX_PASSWORD: usize = 1024;
/// Annonce une clé dans `server_password`.
const KEY_PREFIX: &str = "synkeus-cle:";

pub type Key = [u8; 32];

/// Argon2id, 19 Mio, 2 passes : client et serveur doivent faire exactement
/// le même calcul, ces paramètres ne peuvent donc pas changer.
pub fn derive(password: &str, salt: &[u8]) -> Option<Key> {
    if password.len() > MAX_PASSWORD {
        return None;
    }
    let params = Params::new(19 * 1024, 2, 1, Some(32)).ok()?;
    let mut out = Key::default();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut out)
        .ok()?;
    Some(out)
}

/// Client : clé à enregistrer et à envoyer, pour le sel (hexadécimal) reçu
/// dans `Welcome`.
pub fn client_key(password: &str, salt: &str) -> Option<String> {
    let salt = hex::decode(salt).ok().filter(|s| s.len() >= 16)?;
    Some(format!("{KEY_PREFIX}{}", hex::encode(derive(password, &salt)?)))
}

/// Serveur : clé reçue dans `server_password`, ou `None` si c'est un mot de passe.
pub fn parse_key(given: &str) -> Option<Key> {
    let mut key = Key::default();
    hex::decode_to_slice(given.strip_prefix(KEY_PREFIX)?, &mut key).ok()?;
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_key_on_both_sides() {
        let salt = "000102030405060708090a0b0c0d0e0f";
        let sent = client_key("mot de passe", salt).unwrap();
        assert_eq!(parse_key(&sent), derive("mot de passe", &hex::decode(salt).unwrap()));
        assert_eq!(parse_key("mot de passe"), None);
        assert_eq!(client_key("mot de passe", "00"), None, "sel trop court");
    }
}
