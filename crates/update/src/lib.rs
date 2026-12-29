//! Catalogue signé d'une version de Synkeus.
//!
//! Le propriétaire signe le catalogue avec sa clé, qui ne quitte pas son
//! ordinateur, puis le dépose avec les paquets sur son serveur relais. Le
//! serveur ne fait que les transmettre : les applications ne croient que la
//! signature. Un serveur piraté ne peut donc ni diffuser un faux paquet, ni
//! faire revenir à une version précédente.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use aws_lc_rs::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Nom du catalogue, dans le dossier du serveur comme dans son adresse.
pub const CATALOG_FILE: &str = "version.json";
/// Taille maximale du catalogue.
pub const MAX_CATALOG: u64 = 64 * 1024;
/// Taille maximale d'un paquet.
pub const MAX_PACKAGE: u64 = 1024 * 1024 * 1024;

/// Clés publiques dont la signature est acceptée. Pour en changer, publier
/// d'abord une version qui accepte l'ancienne et la nouvelle.
const PUBLIC_KEYS: &[&str] = &[include_str!("../cle-publique.txt")];

/// Une signature faite pour autre chose ne vaut rien ici.
const CONTEXT: &[u8] = b"synkeus-mise-a-jour-1\n";

/// Une version, et ses paquets par système : `linux-x86_64-deb`,
/// `windows-x86_64-msi`, `android-aarch64-apk`…
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub version: String,
    /// Nouveautés, en quelques lignes.
    #[serde(default)]
    pub notes: String,
    pub files: BTreeMap<String, Package>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Package {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

/// Le catalogue tel qu'il est transmis : son texte exact, et sa signature.
#[derive(Serialize, Deserialize)]
struct Signed {
    catalog: String,
    signature: String,
}

fn message(catalog: &str) -> Vec<u8> {
    [CONTEXT, catalog.as_bytes()].concat()
}

/// Lit un catalogue après avoir vérifié sa signature.
pub fn open(signed: &[u8]) -> Result<Catalog> {
    open_with(signed, PUBLIC_KEYS)
}

fn open_with(signed: &[u8], keys: &[&str]) -> Result<Catalog> {
    let signed: Signed = serde_json::from_slice(signed).context("catalogue des versions illisible")?;
    let signature = hex::decode(&signed.signature).context("signature illisible")?;
    let message = message(&signed.catalog);
    let valid = keys
        .iter()
        .filter_map(|k| hex::decode(k.trim()).ok())
        .any(|k| UnparsedPublicKey::new(&ED25519, k).verify(&message, &signature).is_ok());
    ensure!(valid, "signature de la mise à jour refusée");
    let catalog: Catalog = serde_json::from_str(&signed.catalog).context("catalogue des versions illisible")?;
    parse_version(&catalog.version).context("numéro de version invalide")?;
    for p in catalog.files.values() {
        ensure!(safe_name(&p.name), "nom de paquet refusé : {}", p.name);
        ensure!(p.size <= MAX_PACKAGE, "paquet trop gros : {}", p.name);
    }
    Ok(catalog)
}

/// « 1.2.3 » seulement.
fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let mut parts = v.split('.').map(|p| p.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

impl Catalog {
    /// Cette version est-elle plus récente que `current` ?
    pub fn newer_than(&self, current: &str) -> bool {
        matches!((parse_version(&self.version), parse_version(current)), (Some(a), Some(b)) if a > b)
    }

    /// Paquet pour ce système et ce type d'installation (`deb`, `msi`…).
    pub fn package(&self, format: &str) -> Option<&Package> {
        self.files
            .get(&key(std::env::consts::OS, std::env::consts::ARCH, format))
    }
}

fn key(os: &str, arch: &str, format: &str) -> String {
    format!("{os}-{arch}-{format}")
}

/// Nom de fichier simple : ni dossier, ni fichier caché.
pub fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(['.', '-'])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

impl Package {
    /// Copie le paquet en vérifiant sa taille et sa somme. Ce qui a été copié
    /// est ce qui a été vérifié : l'original peut changer ensuite.
    pub fn copy(&self, from: impl Read, to: &mut impl Write) -> Result<()> {
        let mut check = self.check();
        // Un octet de trop suffit à refuser le fichier.
        let mut from = from.take(self.size + 1);
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = from.read(&mut buf)?;
            if n == 0 {
                break;
            }
            check.update(&buf[..n])?;
            to.write_all(&buf[..n])?;
        }
        to.flush()?;
        check.finish()
    }

    /// Vérification au fil de l'eau, pendant un téléchargement.
    pub fn check(&self) -> Check {
        Check {
            size: self.size,
            sha256: self.sha256.to_ascii_lowercase(),
            received: 0,
            hasher: Sha256::new(),
        }
    }
}

pub struct Check {
    size: u64,
    sha256: String,
    received: u64,
    hasher: Sha256,
}

impl Check {
    pub fn update(&mut self, data: &[u8]) -> Result<()> {
        self.received += data.len() as u64;
        ensure!(self.received <= self.size, "paquet plus gros qu'annoncé");
        self.hasher.update(data);
        Ok(())
    }

    pub fn received(&self) -> u64 {
        self.received
    }

    pub fn finish(self) -> Result<()> {
        ensure!(self.received == self.size, "paquet incomplet");
        ensure!(hex::encode(self.hasher.finalize()) == self.sha256, "paquet altéré");
        Ok(())
    }
}

/// Vérifie une mise à jour téléchargée dans `from` et la recopie dans `to`,
/// dossier que seul le programme appelant peut modifier. Renvoie sa version
/// et le paquet prêt à installer.
pub fn take(from: &Path, to: &Path, format: &str, current: &str) -> Result<(String, PathBuf)> {
    let mut signed = Vec::new();
    std::fs::File::open(from.join(CATALOG_FILE))
        .context("mise à jour introuvable")?
        .take(MAX_CATALOG)
        .read_to_end(&mut signed)?;
    take_signed(&open(&signed)?, from, to, format, current)
}

fn take_signed(catalog: &Catalog, from: &Path, to: &Path, format: &str, current: &str) -> Result<(String, PathBuf)> {
    ensure!(
        catalog.newer_than(current),
        "la version {} n'est pas plus récente que la {current}",
        catalog.version
    );
    let Some(package) = catalog.package(format) else {
        bail!("pas de paquet {format} pour ce système");
    };
    let path = to.join(&package.name);
    let mut copy = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
    package.copy(std::fs::File::open(from.join(&package.name))?, &mut copy)?;
    copy.sync_all()?;
    Ok((catalog.version.clone(), path))
}

// ---------------------------------------------------------------- publication

/// Crée une paire de clés : clé privée (PKCS #8) et clé publique.
pub fn new_key() -> Result<(Vec<u8>, String)> {
    let private = Ed25519KeyPair::generate_pkcs8(&aws_lc_rs::rand::SystemRandom::new())
        .ok()
        .context("création de la clé impossible")?;
    let public = public_key(private.as_ref())?;
    Ok((private.as_ref().to_vec(), public))
}

pub fn public_key(private: &[u8]) -> Result<String> {
    Ok(hex::encode(load_key(private)?.public_key().as_ref()))
}

fn load_key(private: &[u8]) -> Result<Ed25519KeyPair> {
    Ed25519KeyPair::from_pkcs8(private).ok().context("clé privée illisible")
}

/// Système, processeur et type d'un paquet, d'après son nom ; `None` pour un
/// fichier qui n'est pas un paquet de l'application.
pub fn package_key(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if !lower.starts_with("synkeus") || lower.starts_with("synkeus-server") {
        return None;
    }
    let format = lower.rsplit('.').next()?;
    let os = match format {
        "msi" | "exe" => "windows",
        "deb" | "rpm" | "appimage" => "linux",
        "dmg" => "macos",
        "apk" => "android",
        _ => return None,
    };
    let arch = if lower.contains("arm64") || lower.contains("aarch64") {
        "aarch64"
    } else if ["x86_64", "amd64", "x64"].iter().any(|a| lower.contains(a)) {
        "x86_64"
    } else {
        return None;
    };
    Some(key(os, arch, format))
}

/// Écrit dans `dir` le catalogue signé des paquets qui s'y trouvent.
pub fn publish(dir: &Path, version: &str, notes: &str, private: &[u8]) -> Result<Catalog> {
    ensure!(
        parse_version(version).is_some(),
        "numéro de version invalide : {version}"
    );
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("lecture de {}", dir.display()))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(key) = package_key(&name) else { continue };
        ensure!(safe_name(&name), "nom de paquet refusé : {name}");
        // Un paquet d'une autre version, oublié là, serait proposé à tort.
        ensure!(
            name.split(['_', '-']).any(|part| part == version),
            "{name} n'est pas un paquet de la version {version}"
        );
        let mut hasher = Sha256::new();
        let size = std::io::copy(&mut std::fs::File::open(entry.path())?, &mut hasher)?;
        let package = Package {
            name: name.clone(),
            size,
            sha256: hex::encode(hasher.finalize()),
        };
        if let Some(other) = files.insert(key, package) {
            bail!("deux paquets pour le même système : {} et {name}", other.name);
        }
    }
    ensure!(!files.is_empty(), "aucun paquet de SynKeus dans {}", dir.display());
    let catalog = Catalog {
        version: version.into(),
        notes: notes.trim().into(),
        files,
    };
    let signed = sign(&catalog, private)?;
    ensure!(signed.len() as u64 <= MAX_CATALOG, "nouveautés trop longues");
    std::fs::write(dir.join(CATALOG_FILE), signed)?;
    Ok(catalog)
}

fn sign(catalog: &Catalog, private: &[u8]) -> Result<Vec<u8>> {
    let catalog = serde_json::to_string(catalog)?;
    let signature = hex::encode(load_key(private)?.sign(&message(&catalog)).as_ref());
    Ok(serde_json::to_vec_pretty(&Signed { catalog, signature })?)
}

/// La clé privée correspond-elle à une clé acceptée par les applications ?
pub fn is_trusted(private: &[u8]) -> Result<bool> {
    let public = public_key(private)?;
    Ok(PUBLIC_KEYS.iter().any(|k| k.trim() == public))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("synkeus-maj-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn signature() {
        let dir = temp("signature");
        std::fs::write(dir.join("Synkeus_1.2.3_amd64.deb"), b"paquet").unwrap();
        std::fs::write(dir.join("synkeus-server-1.2.3-x86_64.tar.gz"), b"autre").unwrap();
        let (key, public) = new_key().unwrap();
        let published = publish(&dir, "1.2.3", "Nouveau\n", &key).unwrap();
        assert_eq!(published.files.keys().collect::<Vec<_>>(), ["linux-x86_64-deb"]);

        let signed = std::fs::read(dir.join(CATALOG_FILE)).unwrap();
        assert_eq!(open_with(&signed, &[&public]).unwrap(), published);
        // Autre clé, ou un seul caractère changé : refusé.
        let (_, other) = new_key().unwrap();
        assert!(open_with(&signed, &[&other]).is_err());
        let forged = String::from_utf8(signed).unwrap().replace("1.2.3", "1.2.4");
        assert!(open_with(forged.as_bytes(), &[&public]).is_err());

        // Paquet d'une autre version oublié dans le dossier.
        assert!(publish(&dir, "1.2.4", "", &key).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn packages_are_checked() {
        let (from, to) = (temp("de"), temp("vers"));
        let format = "deb";
        let package = Package {
            name: "paquet.deb".into(),
            size: 6,
            sha256: hex::encode(Sha256::digest(b"paquet")),
        };
        let catalog = Catalog {
            version: "0.11.0".into(),
            notes: String::new(),
            files: [(key(std::env::consts::OS, std::env::consts::ARCH, format), package)].into(),
        };
        let take = |content: &[u8], current: &str| {
            std::fs::write(from.join("paquet.deb"), content).unwrap();
            let _ = std::fs::remove_file(to.join("paquet.deb"));
            take_signed(&catalog, &from, &to, format, current)
        };
        let (version, path) = take(b"paquet", "0.10.9").unwrap();
        assert_eq!(
            (version.as_str(), std::fs::read(path).unwrap()),
            ("0.11.0", b"paquet".to_vec())
        );
        assert!(take(b"paquets", "0.10.9").is_err(), "taille");
        assert!(take(b"pirate", "0.10.9").is_err(), "somme");
        assert!(take(b"paque", "0.10.9").is_err(), "incomplet");
        assert!(take(b"paquet", "0.11.0").is_err(), "même version");
        assert!(take(b"paquet", "0.12.0").is_err(), "retour en arrière");
        for dir in [from, to] {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn versions_and_names() {
        let v = |version: &str| Catalog {
            version: version.into(),
            notes: String::new(),
            files: BTreeMap::new(),
        };
        assert!(v("0.10.0").newer_than("0.9.9"));
        assert!(!v("0.10.0").newer_than("0.10.0"));
        assert!(!v("0.10").newer_than("0.9.0"));
        assert!(safe_name("Synkeus_0.11.0_x64_fr-FR.msi"));
        for name in ["", "..", "../a", "a/b", r"a\b", ".cache", "-i", "a b"] {
            assert!(!safe_name(name), "{name}");
        }
        for (name, key) in [
            ("Synkeus_0.11.0_x64_fr-FR.msi", "windows-x86_64-msi"),
            ("Synkeus_0.11.0_x64-setup.exe", "windows-x86_64-exe"),
            ("Synkeus-0.11.0-1.x86_64.rpm", "linux-x86_64-rpm"),
            ("Synkeus_0.11.0_arm64.deb", "linux-aarch64-deb"),
            ("Synkeus_0.11.0_amd64.AppImage", "linux-x86_64-appimage"),
            ("Synkeus_0.11.0_aarch64.dmg", "macos-aarch64-dmg"),
            ("SynKeus_0.11.0_android_arm64.apk", "android-aarch64-apk"),
        ] {
            assert_eq!(package_key(name).as_deref(), Some(key), "{name}");
        }
        assert_eq!(package_key("synkeus-server-0.11.0-x86_64-pc-windows-msvc.zip"), None);
    }
}
