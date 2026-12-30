//! Mises à jour des applications : le serveur transmet tels quels les fichiers
//! que le propriétaire dépose dans `<données>/mises-a-jour` (voir
//! `deploy/publier-mise-a-jour.sh`), ou ceux livrés avec le serveur dans
//! l'image Docker. Il n'a pas à être cru : les applications vérifient la
//! signature du catalogue. Comme les paquets sont publics, aucun mot de passe
//! n'est demandé.

use std::path::{Path, PathBuf};
use std::time::Duration;

use synkeus_update::{CATALOG_FILE, Catalog, safe_name};
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Semaphore;
use tokio::time::timeout;

/// Début de l'adresse des fichiers.
pub const PATH: &str = "/maj/";
/// Téléchargements simultanés, au plus.
const MAX_DOWNLOADS: usize = 32;
/// Un client qui ne lit plus libère sa place.
const STALLED: Duration = Duration::from_secs(30);

pub struct Updates {
    /// Dossier où déposer des paquets, puis celui des paquets livrés avec le
    /// serveur, s'il y en a.
    dirs: Vec<PathBuf>,
    slots: Semaphore,
}

impl Updates {
    pub fn new(data_dir: &Path, bundled: Option<&Path>) -> Self {
        Self {
            dirs: std::iter::once(data_dir.join("mises-a-jour"))
                .chain(bundled.map(Path::to_path_buf))
                .collect(),
            slots: Semaphore::new(MAX_DOWNLOADS),
        }
    }

    /// Dossier où le propriétaire dépose des paquets.
    pub fn dir(&self) -> &Path {
        &self.dirs[0]
    }

    /// Catalogue proposé et son dossier : la version la plus récente parmi
    /// celles que les applications accepteront. Un dépôt oublié ne cache donc
    /// pas les paquets d'une image plus récente.
    pub fn current(&self) -> Option<(Catalog, &Path)> {
        newest(
            self.dirs
                .iter()
                .filter_map(|dir| Some((read_catalog(dir)?, dir.as_path()))),
        )
    }

    /// Répond avec le fichier `name`.
    pub async fn send<S: AsyncWrite + Unpin>(&self, stream: &mut S, name: &str, addr: &str) {
        let Ok(_slot) = self.slots.try_acquire() else {
            return drop(stream.write_all(&head("503 Service Unavailable", 0)).await);
        };
        let Some((mut file, size)) = self.open(name).await else {
            return drop(stream.write_all(&head("404 Not Found", 0)).await);
        };
        if name != CATALOG_FILE {
            tracing::info!("{addr} : téléchargement de {name}");
        }
        if stream.write_all(&head_for(name, size)).await.is_err() {
            return;
        }
        let mut buf = vec![0u8; 64 * 1024];
        let mut left = size;
        while left > 0 {
            let max = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            let Ok(n @ 1..) = file.read(&mut buf[..max]).await else {
                return;
            };
            left -= n as u64;
            if !matches!(timeout(STALLED, stream.write_all(&buf[..n])).await, Ok(Ok(()))) {
                return;
            }
        }
        let _ = timeout(STALLED, stream.flush()).await;
    }

    async fn open(&self, name: &str) -> Option<(tokio::fs::File, u64)> {
        if !safe_name(name) {
            return None;
        }
        // Le catalogue et ses paquets viennent du même dossier : les deux
        // peuvent contenir un fichier du même nom.
        let dir = self.current().map_or(self.dir(), |(_, dir)| dir);
        let file = tokio::fs::File::open(dir.join(name)).await.ok()?;
        let meta = file.metadata().await.ok()?;
        meta.is_file().then_some((file, meta.len()))
    }
}

/// À version égale, le premier : les paquets déposés par le propriétaire.
fn newest<'a>(catalogs: impl Iterator<Item = (Catalog, &'a Path)>) -> Option<(Catalog, &'a Path)> {
    catalogs.reduce(|best, other| {
        if other.0.newer_than(&best.0.version) {
            other
        } else {
            best
        }
    })
}

fn read_catalog(dir: &Path) -> Option<Catalog> {
    let signed = std::fs::read(dir.join(CATALOG_FILE)).ok()?;
    match synkeus_update::open(&signed) {
        Ok(catalog) => Some(catalog),
        Err(e) => {
            tracing::warn!("mise à jour ignorée ({}) : {e:#}", dir.display());
            None
        }
    }
}

/// En-tête d'un fichier : un navigateur l'enregistre sans chercher à l'afficher,
/// et Android reconnaît une application à installer.
fn head_for(name: &str, len: u64) -> Vec<u8> {
    typed("200 OK", mime(name), len)
}

fn mime(name: &str) -> &'static str {
    if name.ends_with(".apk") {
        "application/vnd.android.package-archive"
    } else {
        "application/octet-stream"
    }
}

fn head(status: &str, len: u64) -> Vec<u8> {
    typed(status, mime(""), len)
}

fn typed(status: &str, mime: &str, len: u64) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {len}\r\n\
         Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\r\n"
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_files_of_the_directory() {
        let data = std::env::temp_dir().join(format!("synkeus-serveur-maj-{}", std::process::id()));
        let updates = Updates::new(&data, None);
        std::fs::create_dir_all(updates.dir().join("dossier")).unwrap();
        std::fs::write(data.join("ids.json"), "secret").unwrap();
        std::fs::write(updates.dir().join("paquet.deb"), "paquet").unwrap();
        for (name, expected) in [
            ("paquet.deb", "200"),
            ("absent.deb", "404"),
            ("../ids.json", "404"),
            ("dossier", "404"),
            ("", "404"),
        ] {
            let mut out = Vec::new();
            updates.send(&mut out, name, "test").await;
            let out = String::from_utf8(out).unwrap();
            assert!(out.starts_with(&format!("HTTP/1.1 {expected} ")), "{name} : {out}");
            assert_eq!(out.ends_with("\r\n\r\npaquet"), expected == "200", "{name}");
        }
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn most_recent_version_first() {
        let choice = |versions: &[(&str, &'static str)]| {
            newest(versions.iter().map(|&(version, dir)| {
                let catalog = Catalog {
                    version: version.into(),
                    notes: String::new(),
                    files: Default::default(),
                };
                (catalog, Path::new(dir))
            }))
            .map(|(_, dir)| dir.to_str().unwrap())
        };
        assert_eq!(choice(&[("1.0.0", "depot"), ("1.0.1", "image")]), Some("image"));
        assert_eq!(choice(&[("1.0.10", "depot"), ("1.0.9", "image")]), Some("depot"));
        assert_eq!(choice(&[("1.0.1", "depot"), ("1.0.1", "image")]), Some("depot"));
        assert_eq!(choice(&[("1.0.1", "image")]), Some("image"));
        assert_eq!(choice(&[]), None);
    }
}
