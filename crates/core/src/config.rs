//! Réglages du client, enregistrés en TOML dans le dossier de configuration
//! de l'utilisateur, pour être retrouvés au lancement suivant.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rand::Rng;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Adresse du serveur : « serveur.exemple.org », « hote:8443 » ou « wss://… ».
    pub server_address: String,
    /// Clé tirée du mot de passe du serveur, propre à ce serveur : elle le
    /// remplace pour s'y connecter, sans le révéler.
    pub server_key: String,
    /// Mot de passe du serveur en clair, laissé par la 0.7.0 et avant.
    /// Effacé dès que la clé est obtenue ; plus jamais écrit sinon.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub server_password: String,
    /// Se connecter au serveur dès le lancement.
    pub auto_connect: bool,
    /// Fermer la fenêtre la cache dans la zone de notification.
    pub close_to_tray: bool,
    /// Dernier numéro saisi pour une prise en main.
    pub last_remote_id: String,
    /// Accès sans surveillance : les demandes accompagnées du bon mot de passe
    /// sont acceptées automatiquement.
    pub unattended: bool,
    /// Empreinte Argon2 du mot de passe d'accès sans surveillance.
    pub unattended_password_hash: String,
    /// Accès sans surveillance : ne pas montrer sur cet écran la flèche
    /// colorée des contrôleurs entrés avec le mot de passe. Non choisi :
    /// cachée par le service système, montrée par l'application.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide_cursors: Option<bool>,
    /// Service système : installer les mises à jour sans demander.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto_update: bool,
    /// Clé secrète de cet appareil : le serveur lui associe toujours le même numéro.
    pub device_key: String,
    /// Certificats approuvés manuellement : « hôte:port » → empreinte SHA-256.
    pub trusted_certificates: BTreeMap<String, String>,
    pub video: VideoSettings,
    /// Partager le presse-papier (texte) pendant les sessions.
    pub share_clipboard: bool,
    /// Dossier des fichiers reçus (vide : « Téléchargements/Synkeus »).
    pub download_dir: String,
    /// Nom de cet appareil, montré à l'autre personne (vide : nom de
    /// l'ordinateur).
    pub device_name: String,
}

impl Config {
    /// Nom annoncé aux pairs : celui choisi, ou à défaut le nom de l'ordinateur.
    pub fn device_name(&self) -> String {
        let chosen = synkeus_proto::clean_name(&self.device_name);
        if chosen.is_empty() { host_name() } else { chosen }
    }

    /// Cacher la flèche d'un contrôleur entré avec le mot de passe d'accès ?
    /// `service` : l'hôte est le service système.
    pub fn hides_cursors(&self, service: bool) -> bool {
        self.hide_cursors.unwrap_or(service)
    }
}

/// Nom de l'ordinateur (réseau), nettoyé.
pub fn host_name() -> String {
    // Android donne « localhost » à tous les appareils.
    #[cfg(target_os = "android")]
    if let Some(name) = synkeus_system::android::device_name() {
        return synkeus_proto::clean_name(&name);
    }
    synkeus_proto::clean_name(&gethostname::gethostname().to_string_lossy())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VideoSettings {
    /// Images par seconde envoyées quand l'écran change.
    pub fps: u8,
    /// Qualité JPEG (1 à 100).
    pub quality: u8,
    /// Largeur maximale de l'image transmise (réduite au-delà). L'écran est
    /// transmis à sa taille native jusqu'à cette largeur : le réduire rend
    /// le texte flou, et coûte plus de temps que l'encodage gagné.
    pub max_width: u32,
    /// Utiliser la vidéo H.264 quand le contrôleur sait la décoder.
    pub h264: bool,
    /// Débit visé en H.264, en kbit/s (0 : selon la taille de l'écran).
    pub bitrate_kbps: u32,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            fps: 15,
            quality: 70,
            max_width: MAX_WIDTH,
            h264: true,
            bitrate_kbps: 0,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            server_address: String::new(),
            server_key: String::new(),
            server_password: String::new(),
            auto_connect: true,
            close_to_tray: false,
            last_remote_id: String::new(),
            unattended: false,
            unattended_password_hash: String::new(),
            hide_cursors: None,
            auto_update: false,
            device_key: String::new(),
            trusted_certificates: BTreeMap::new(),
            video: VideoSettings::default(),
            share_clipboard: true,
            download_dir: String::new(),
            device_name: String::new(),
        }
    }
}

/// Dossier de configuration : `SYNKEUS_CONFIG_DIR`, sinon celui du système
/// (`~/.config/synkeus`, `%APPDATA%\Synkeus\Synkeus\config`, etc.).
pub fn default_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SYNKEUS_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    directories::ProjectDirs::from("org", "Synkeus", "Synkeus")
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".synkeus"))
}

fn file(dir: &Path) -> PathBuf {
    dir.join("config.toml")
}

/// Largeur maximale par défaut : 4K.
const MAX_WIDTH: u32 = 3840;
/// Ancienne valeur par défaut (jusqu'à la 0.3.0), enregistrée dans les
/// configurations existantes : remplacée par la nouvelle.
const OLD_MAX_WIDTH: u32 = 1920;

/// Charge la configuration (ou la crée) et garantit une clé d'appareil.
pub fn load(dir: &Path) -> Result<Config> {
    let path = file(dir);
    let mut cfg = match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).with_context(|| format!("configuration invalide : {}", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
        Err(e) => return Err(e).with_context(|| format!("lecture de {}", path.display())),
    };
    if cfg.video.max_width == OLD_MAX_WIDTH {
        cfg.video.max_width = MAX_WIDTH;
    }
    if cfg.device_key.len() < 32 {
        let bytes: [u8; 32] = rand::rng().random();
        cfg.device_key = hex::encode(bytes);
        save(dir, &cfg)?;
    }
    Ok(cfg)
}

/// Clé d'appareil d'une configuration déjà enregistrée, sans rien créer.
pub fn saved_device_key(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file(dir)).ok()?;
    let cfg: Config = toml::from_str(&text).ok()?;
    (cfg.device_key.len() >= 32).then_some(cfg.device_key)
}

/// Remplace la configuration par la seule clé d'appareil : le reste
/// (mots de passe, serveur) disparaît, mais une configuration créée plus
/// tard dans ce dossier retrouvera le même numéro.
pub fn keep_only_device_key(dir: &Path, device_key: String) -> Result<()> {
    save(
        dir,
        &Config {
            device_key,
            ..Config::default()
        },
    )
}

pub fn save(dir: &Path, cfg: &Config) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("création de {}", dir.display()))?;
    let path = file(dir);
    let tmp = path.with_extension("toml.tmp");
    let text = toml::to_string_pretty(cfg)?;
    write_private(&tmp, text.as_bytes())?;
    std::fs::rename(&tmp, &path).with_context(|| format!("écriture de {}", path.display()))?;
    Ok(())
}

/// Le fichier contient la clé d'appareil et celle du serveur : lisible par son seul propriétaire.
fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(data)?;
    }
    #[cfg(not(unix))]
    std::fs::write(path, data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_device_key() {
        let dir = std::env::temp_dir().join(format!("synkeus-cfg-{}", std::process::id()));
        let cfg = load(&dir).unwrap();
        assert_eq!(cfg.device_key.len(), 64);
        let mut changed = cfg.clone();
        changed.server_address = "exemple.org".into();
        save(&dir, &changed).unwrap();
        assert_eq!(load(&dir).unwrap(), changed);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cursors_hidden_by_default_for_the_service_only() {
        // Configuration d'une version précédente : rien n'a été choisi.
        let old: Config = toml::from_str("unattended = true").unwrap();
        assert!(old.hides_cursors(true), "service système");
        assert!(!old.hides_cursors(false), "application");
        // Un choix l'emporte, et survit à l'enregistrement.
        for choice in [true, false] {
            let cfg = Config {
                hide_cursors: Some(choice),
                ..Config::default()
            };
            let read: Config = toml::from_str(&toml::to_string_pretty(&cfg).unwrap()).unwrap();
            assert_eq!((read.hides_cursors(true), read.hides_cursors(false)), (choice, choice));
        }
    }

    #[test]
    fn device_key_survives_reset() {
        let dir = std::env::temp_dir().join(format!("synkeus-cfg-key-{}", std::process::id()));
        assert_eq!(saved_device_key(&dir), None, "rien n'est créé");
        assert!(!dir.exists());
        let mut cfg = load(&dir).unwrap();
        cfg.server_password = "secret".into();
        cfg.server_key = "cle".into();
        cfg.unattended_password_hash = "empreinte".into();
        save(&dir, &cfg).unwrap();

        let key = saved_device_key(&dir).unwrap();
        assert_eq!(key, cfg.device_key);
        std::fs::remove_dir_all(&dir).unwrap();
        keep_only_device_key(&dir, key).unwrap();
        let kept = load(&dir).unwrap();
        assert_eq!(kept.device_key, cfg.device_key);
        assert!(
            kept.server_password.is_empty() && kept.server_key.is_empty() && kept.unattended_password_hash.is_empty()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
