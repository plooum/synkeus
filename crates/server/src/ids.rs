//! Attribution des numéros. Chaque appareil s'identifie par une clé secrète ;
//! le serveur n'en garde que l'empreinte SHA-256, associée à son numéro, pour
//! qu'un appareil retrouve toujours le même numéro.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize, Default)]
struct Stored {
    /// Empreinte de la clé d'appareil → numéro.
    devices: BTreeMap<String, String>,
}

pub struct IdRegistry {
    path: PathBuf,
    id_length: u8,
    stored: Stored,
    used: HashSet<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum IdError {
    Full,
}

impl IdRegistry {
    pub fn load(path: &Path, id_length: u8) -> Result<Self> {
        let stored: Stored = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).with_context(|| format!("fichier {} illisible", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Stored::default(),
            Err(e) => return Err(e).with_context(|| format!("lecture de {}", path.display())),
        };
        let used = stored.devices.values().cloned().collect();
        Ok(Self {
            path: path.to_path_buf(),
            id_length,
            stored,
            used,
        })
    }

    pub fn len(&self) -> usize {
        self.stored.devices.len()
    }

    /// Numéro de l'appareil, attribué au besoin. Les numéros déjà attribués
    /// sont conservés même si la longueur configurée change.
    pub fn id_for(&mut self, device_key: &str) -> Result<String, IdError> {
        let hash = hex::encode(Sha256::digest(device_key.as_bytes()));
        if let Some(id) = self.stored.devices.get(&hash) {
            return Ok(id.clone());
        }
        let id = self.allocate()?;
        self.stored.devices.insert(hash, id.clone());
        self.used.insert(id.clone());
        if let Err(e) = self.save() {
            tracing::error!("impossible d'enregistrer les numéros : {e:#}");
        }
        Ok(id)
    }

    fn allocate(&self) -> Result<String, IdError> {
        let len = u32::from(self.id_length);
        let low = 10u64.pow(len - 1);
        let high = 10u64.pow(len);
        let capacity = high - low;
        let taken = self.used.iter().filter(|id| id.len() == len as usize).count() as u64;
        // Au-delà de 90 % d'occupation, le tirage aléatoire devient lent et
        // les numéros trop faciles à deviner : on refuse.
        if taken * 10 >= capacity * 9 {
            return Err(IdError::Full);
        }
        let mut rng = rand::rng();
        loop {
            let id = rng.random_range(low..high).to_string();
            if !self.used.contains(&id) {
                return Ok(id);
            }
        }
    }

    fn save(&self) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.stored)?)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_and_unique() {
        let dir = std::env::temp_dir().join(format!("synkeus-ids-{}", std::process::id()));
        let path = dir.join("ids.json");
        let _ = std::fs::remove_file(&path);
        let mut reg = IdRegistry::load(&path, 3).unwrap();
        let a = reg.id_for("cle-a").unwrap();
        let b = reg.id_for("cle-b").unwrap();
        assert_eq!(a.len(), 3);
        assert_ne!(a, b);
        assert_eq!(reg.id_for("cle-a").unwrap(), a);

        let mut reloaded = IdRegistry::load(&path, 6).unwrap();
        assert_eq!(reloaded.id_for("cle-a").unwrap(), a, "un numéro attribué ne change pas");
        assert_eq!(reloaded.id_for("cle-c").unwrap().len(), 6);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn full() {
        let path = std::env::temp_dir().join(format!("synkeus-ids-full-{}/ids.json", std::process::id()));
        let mut reg = IdRegistry::load(&path, 3).unwrap();
        let mut n = 0;
        while reg.id_for(&format!("cle-{n}")).is_ok() {
            n += 1;
        }
        assert_eq!(n, 810);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
