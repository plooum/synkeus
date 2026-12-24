//! Empreintes des mots de passe : le serveur n'en enregistre, et n'en garde
//! en mémoire, aucun en clair. L'empreinte est le SHA-256 de la clé Argon2id
//! tirée du mot de passe (voir [`synkeus_proto::password`]).

use std::fmt;

use anyhow::{Context, Result, bail};
use rand::Rng;
use sha2::{Digest, Sha256};
use synkeus_proto::password::{self, Key, MAX_PASSWORD};
use tokio::sync::Semaphore;

const PREFIX: &str = "$argon2id-sha256$m=19456,t=2,p=1$";

/// Mot de passe connu par sa seule empreinte.
#[derive(Debug, Clone, PartialEq)]
pub struct Secret {
    salt: [u8; 16],
    /// SHA-256 de la clé.
    check: [u8; 32],
    /// Empreinte enregistrée : son sel sera le même au prochain démarrage,
    /// les clients peuvent donc garder la clé qui en dépend.
    pub saved: bool,
}

impl Secret {
    /// Valeur lue dans la configuration : empreinte reprise telle quelle, ou
    /// mot de passe en clair, aussitôt haché.
    pub fn from_config(value: &str) -> Result<Self> {
        if is_hash(value) {
            Self::parse(value).context("empreinte de mot de passe illisible dans la configuration")
        } else {
            Self::hash(value)
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        let (salt, check) = value.strip_prefix(PREFIX)?.split_once('$')?;
        let mut secret = Self {
            salt: [0; 16],
            check: [0; 32],
            saved: true,
        };
        hex::decode_to_slice(salt, &mut secret.salt).ok()?;
        hex::decode_to_slice(check, &mut secret.check).ok()?;
        Some(secret)
    }

    pub fn hash(password: &str) -> Result<Self> {
        Self::with_salt(password, rand::rng().random())
    }

    pub fn with_salt(password: &str, salt: [u8; 16]) -> Result<Self> {
        let Some(key) = password::derive(password, &salt) else {
            bail!("mot de passe trop long ({MAX_PASSWORD} octets au plus)");
        };
        Ok(Self {
            salt,
            check: Sha256::digest(key).into(),
            saved: false,
        })
    }

    pub fn verify(&self, password: &str) -> bool {
        password::derive(password, &self.salt).is_some_and(|k| self.verify_key(&k))
    }

    /// Sans calcul Argon2 : la clé a déjà été tirée du mot de passe.
    pub fn verify_key(&self, key: &Key) -> bool {
        let given: [u8; 32] = Sha256::digest(key).into();
        given.iter().zip(&self.check).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }

    pub fn salt(&self) -> [u8; 16] {
        self.salt
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{PREFIX}{}${}", hex::encode(self.salt), hex::encode(self.check))
    }
}

pub fn is_hash(value: &str) -> bool {
    value.starts_with("$argon2")
}

/// Exécute un calcul d'empreinte hors de la boucle réseau, deux à la fois au
/// plus : des essais en rafale n'épuisent ni le processeur ni la mémoire.
pub async fn run<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    static SLOTS: Semaphore = Semaphore::const_new(2);
    let _slot = SLOTS.acquire().await.expect("jamais fermé");
    tokio::task::spawn_blocking(f).await.expect("calcul d'empreinte")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_and_verify() {
        let s = Secret::hash("mot de passe").unwrap();
        let text = s.to_string();
        assert!(is_hash(&text));
        assert!(s.verify("mot de passe") && !s.verify("autre"));
        assert!(!s.verify(&text), "l'empreinte n'est pas un mot de passe");
        let read = Secret::from_config(&text).unwrap();
        assert!(read.saved && read.verify("mot de passe"));
        assert_eq!(read.to_string(), text);
        assert!(!Secret::from_config("en clair").unwrap().saved);
        assert!(Secret::from_config("$argon2id$abîmée").is_err());
    }
}
