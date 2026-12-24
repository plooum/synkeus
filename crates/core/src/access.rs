//! Mot de passe d'accès sans surveillance : empreinte Argon2 et limitation
//! des essais.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use rand::Rng;

/// Longueur minimale du mot de passe d'accès sans surveillance.
pub const MIN_PASSWORD_LEN: usize = 8;

const MAX_FAILURES: usize = 5;
const WINDOW: Duration = Duration::from_secs(10 * 60);

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let bytes: [u8; 16] = rand::rng().random();
    let salt = SaltString::encode_b64(&bytes).map_err(|e| anyhow::anyhow!("sel invalide : {e}"))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| anyhow::anyhow!("calcul de l'empreinte du mot de passe : {e}"))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

/// Après 5 échecs en 10 minutes, l'accès sans surveillance est suspendu
/// jusqu'à ce que le plus ancien échec ait plus de 10 minutes.
#[derive(Default)]
pub struct Lockout {
    failures: VecDeque<Instant>,
}

impl Lockout {
    fn purge(&mut self, now: Instant) {
        while self.failures.front().is_some_and(|t| now.duration_since(*t) > WINDOW) {
            self.failures.pop_front();
        }
    }

    pub fn is_locked(&mut self) -> bool {
        self.purge(Instant::now());
        self.failures.len() >= MAX_FAILURES
    }

    pub fn record_failure(&mut self) {
        let now = Instant::now();
        self.purge(now);
        self.failures.push_back(now);
    }

    pub fn reset(&mut self) {
        self.failures.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_and_lockout() {
        let h = hash_password("correct horse").unwrap();
        assert!(verify_password("correct horse", &h));
        assert!(!verify_password("wrong", &h));
        assert!(!verify_password("x", "pas une empreinte"));

        let mut l = Lockout::default();
        for _ in 0..4 {
            l.record_failure();
        }
        assert!(!l.is_locked());
        l.record_failure();
        assert!(l.is_locked());
        l.reset();
        assert!(!l.is_locked());
    }
}
