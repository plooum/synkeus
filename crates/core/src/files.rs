//! Transferts de fichiers pendant une session, dans les deux sens.
//!
//! L'expéditeur annonce le fichier ([`FileMsg::Offer`]), envoie des morceaux
//! de 64 Kio puis l'empreinte SHA-256. Le destinataire écrit dans un fichier
//! `.synkeus-part` du dossier de réception, vérifie l'empreinte et lui donne
//! son nom définitif. Le serveur relaie ces messages dans l'ordre, sans en
//! perdre, en ralentissant l'expéditeur si besoin.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use sha2::{Digest, Sha256};
use synkeus_proto::{FILE_CHUNK_SIZE, FileMsg, FileOffer, PeerMsg};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::{Event, Shared};

/// Nombre maximal de fichiers reçus en même temps.
const MAX_INCOMING: usize = 8;
const PROGRESS_EVERY: Duration = Duration::from_millis(200);
const PART_SUFFIX: &str = ".synkeus-part";

struct Incoming {
    size: u64,
    received: u64,
    file: tokio::fs::File,
    part: PathBuf,
    target: PathBuf,
    hasher: Sha256,
    last_progress: Instant,
}

pub(crate) struct Transfers {
    shared: Arc<Shared>,
    dir: PathBuf,
    next_id: u64,
    incoming: HashMap<u64, Incoming>,
    outgoing: HashMap<u64, tokio::task::JoinHandle<()>>,
}

impl Transfers {
    pub fn new(shared: Arc<Shared>, dir: PathBuf) -> Self {
        Self {
            shared,
            dir,
            next_id: 1,
            incoming: HashMap::new(),
            outgoing: HashMap::new(),
        }
    }

    fn failed(&self, id: u64, incoming: bool, message: &str) {
        self.shared.emit(Event::TransferFailed {
            id,
            incoming,
            message: message.into(),
        });
    }

    /// Commence l'envoi d'un fichier. `out` est la file d'envoi bornée de la
    /// connexion : l'envoi avance au rythme du réseau.
    pub fn send(&mut self, path: PathBuf, out: mpsc::Sender<Message>) {
        let id = self.next_id;
        self.next_id += 1;
        self.outgoing.retain(|_, task| !task.is_finished());
        let task = tokio::spawn(send_task(self.shared.clone(), id, path, out));
        self.outgoing.insert(id, task);
    }

    /// Annulation par l'utilisateur local.
    pub fn cancel(&mut self, id: u64, incoming: bool, peer_out: &mpsc::UnboundedSender<PeerMsg>) {
        if incoming {
            if self.drop_incoming(id) {
                let _ = peer_out.send(PeerMsg::FileReject { id });
                self.failed(id, true, "Réception annulée.");
            }
        } else if let Some(task) = self.outgoing.remove(&id)
            && !task.is_finished()
        {
            task.abort();
            let _ = peer_out.send(PeerMsg::FileCancel { id });
            self.failed(id, false, "Envoi annulé.");
        }
    }

    /// Le pair abandonne l'envoi d'un fichier qu'il nous envoyait.
    pub fn peer_cancelled(&mut self, id: u64) {
        if self.drop_incoming(id) {
            self.failed(id, true, "Envoi annulé par l'autre utilisateur.");
        }
    }

    /// Le pair refuse ou annule la réception d'un fichier que nous envoyions.
    pub fn peer_rejected(&mut self, id: u64) {
        if let Some(task) = self.outgoing.remove(&id)
            && !task.is_finished()
        {
            task.abort();
            self.failed(id, false, "Réception refusée ou annulée par l'autre utilisateur.");
        }
    }

    fn drop_incoming(&mut self, id: u64) -> bool {
        match self.incoming.remove(&id) {
            Some(t) => {
                drop(t.file);
                let _ = std::fs::remove_file(&t.part);
                true
            }
            None => false,
        }
    }

    /// Traite un message binaire de fichier reçu du pair.
    pub async fn receive(&mut self, msg: FileMsg<'_>, peer_out: &mpsc::UnboundedSender<PeerMsg>) {
        match msg {
            FileMsg::Offer { id, offer } => {
                if self.incoming.len() >= MAX_INCOMING || self.incoming.contains_key(&id) {
                    let _ = peer_out.send(PeerMsg::FileReject { id });
                    return;
                }
                match self.open_incoming(&offer.name).await {
                    Ok((file, part, target)) => {
                        let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        self.incoming.insert(
                            id,
                            Incoming {
                                size: offer.size,
                                received: 0,
                                file,
                                part,
                                target,
                                hasher: Sha256::new(),
                                last_progress: Instant::now(),
                            },
                        );
                        self.shared.emit(Event::TransferStarted {
                            id,
                            incoming: true,
                            name,
                            size: offer.size,
                        });
                    }
                    Err(e) => {
                        let _ = peer_out.send(PeerMsg::FileReject { id });
                        self.shared.emit(Event::Notice {
                            message: format!("Impossible de recevoir « {} » : {e}", offer.name),
                        });
                    }
                }
            }
            FileMsg::Chunk { id, data } => {
                let Some(t) = self.incoming.get_mut(&id) else { return };
                let error = if t.received + data.len() as u64 > t.size {
                    Some("le fichier reçu dépasse la taille annoncée".to_string())
                } else {
                    t.file
                        .write_all(data)
                        .await
                        .err()
                        .map(|e| format!("écriture impossible : {e}"))
                };
                if let Some(e) = error {
                    self.drop_incoming(id);
                    let _ = peer_out.send(PeerMsg::FileReject { id });
                    return self.failed(id, true, &format!("Réception interrompue : {e}."));
                }
                t.hasher.update(data);
                t.received += data.len() as u64;
                if t.last_progress.elapsed() >= PROGRESS_EVERY {
                    t.last_progress = Instant::now();
                    let done = t.received;
                    self.shared.emit(Event::TransferProgress {
                        id,
                        incoming: true,
                        done,
                    });
                }
            }
            FileMsg::End { id, sha256 } => {
                let Some(mut t) = self.incoming.remove(&id) else { return };
                let complete = t.received == t.size && t.hasher.finalize().as_slice() == sha256;
                let flushed = t.file.flush().await.is_ok() && t.file.sync_all().await.is_ok();
                drop(t.file);
                if !complete || !flushed {
                    let _ = std::fs::remove_file(&t.part);
                    return self.failed(id, true, "Fichier incomplet ou corrompu : réception annulée.");
                }
                // Le nom a pu être pris entre-temps.
                let target = if t.target.exists() {
                    unique_target(&self.dir, &t.target)
                } else {
                    t.target
                };
                match tokio::fs::rename(&t.part, &target).await {
                    Ok(()) => self.shared.emit(Event::TransferDone {
                        id,
                        incoming: true,
                        path: target.to_string_lossy().into_owned(),
                    }),
                    Err(e) => {
                        let _ = std::fs::remove_file(&t.part);
                        self.failed(id, true, &format!("Enregistrement impossible : {e}."));
                    }
                }
            }
        }
    }

    async fn open_incoming(&self, name: &str) -> std::io::Result<(tokio::fs::File, PathBuf, PathBuf)> {
        tokio::fs::create_dir_all(&self.dir).await?;
        let mut target = self.dir.join(sanitize_name(name));
        for _ in 0..1000 {
            target = unique_target(&self.dir, &target);
            let part = part_path(&target);
            match tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&part)
                .await
            {
                Ok(file) => return Ok((file, part, target)),
                // Un autre transfert reçoit déjà un fichier de ce nom.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    target = numbered(&target, 1);
                }
                Err(e) => return Err(e),
            }
        }
        Err(std::io::Error::other("trop de fichiers du même nom"))
    }
}

impl Drop for Transfers {
    /// Fin de session : les transferts en cours sont abandonnés.
    fn drop(&mut self) {
        for (id, task) in self.outgoing.drain() {
            if !task.is_finished() {
                task.abort();
                self.shared.emit(Event::TransferFailed {
                    id,
                    incoming: false,
                    message: "Session terminée.".into(),
                });
            }
        }
        let ids: Vec<u64> = self.incoming.keys().copied().collect();
        for id in ids {
            self.drop_incoming(id);
            self.shared.emit(Event::TransferFailed {
                id,
                incoming: true,
                message: "Session terminée.".into(),
            });
        }
    }
}

async fn send_task(shared: Arc<Shared>, id: u64, path: PathBuf, out: mpsc::Sender<Message>) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "fichier".into());
    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(e) => {
            return shared.emit(Event::Notice {
                message: format!("Impossible de lire « {name} » : {e}."),
            });
        }
    };
    let size = match file.metadata().await {
        Ok(m) if m.is_file() => m.len(),
        Ok(_) => {
            return shared.emit(Event::Notice {
                message: format!("« {name} » n'est pas un fichier : les dossiers ne peuvent pas encore être envoyés."),
            });
        }
        Err(e) => {
            return shared.emit(Event::Notice {
                message: format!("Impossible de lire « {name} » : {e}."),
            });
        }
    };
    shared.emit(Event::TransferStarted {
        id,
        incoming: false,
        name: name.clone(),
        size,
    });

    let result: Result<(), String> = async {
        let send = |data: Vec<u8>| out.send(Message::Binary(Bytes::from(data)));
        let lost = |_| "connexion perdue".to_string();
        send(
            FileMsg::Offer {
                id,
                offer: FileOffer { name, size },
            }
            .encode(),
        )
        .await
        .map_err(lost)?;
        let mut buf = vec![0u8; FILE_CHUNK_SIZE];
        let mut hasher = Sha256::new();
        let mut sent = 0u64;
        let mut last_progress = Instant::now();
        loop {
            let n = file
                .read(&mut buf)
                .await
                .map_err(|e| format!("lecture impossible : {e}"))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            send(FileMsg::Chunk { id, data: &buf[..n] }.encode())
                .await
                .map_err(lost)?;
            sent += n as u64;
            if last_progress.elapsed() >= PROGRESS_EVERY {
                last_progress = Instant::now();
                shared.emit(Event::TransferProgress {
                    id,
                    incoming: false,
                    done: sent,
                });
            }
        }
        if sent != size {
            return Err("le fichier a changé pendant l'envoi".into());
        }
        send(
            FileMsg::End {
                id,
                sha256: hasher.finalize().into(),
            }
            .encode(),
        )
        .await
        .map_err(lost)?;
        Ok(())
    }
    .await;

    match result {
        Ok(()) => shared.emit(Event::TransferDone {
            id,
            incoming: false,
            path: path.to_string_lossy().into_owned(),
        }),
        Err(e) => shared.emit(Event::TransferFailed {
            id,
            incoming: false,
            message: format!("Envoi interrompu : {e}."),
        }),
    }
}

/// Dossier de réception par défaut : « Téléchargements/Synkeus ».
pub fn default_download_dir() -> PathBuf {
    #[cfg(target_os = "android")]
    if let Some(dir) = synkeus_system::android::download_dir() {
        return dir;
    }
    let dirs = directories::UserDirs::new();
    let base = dirs
        .as_ref()
        .and_then(|d| d.download_dir().map(Path::to_path_buf))
        .or_else(|| dirs.as_ref().map(|d| d.home_dir().to_path_buf()))
        .unwrap_or_else(std::env::temp_dir);
    base.join("Synkeus")
}

/// Nom de fichier sûr sur tous les systèmes : sans chemin, sans caractère
/// interdit, sans nom réservé de Windows.
pub fn sanitize_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut cleaned = cleaned
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if cleaned.is_empty() {
        cleaned = "fichier".into();
    }
    let stem = cleaned.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        cleaned.insert(0, '_');
    }
    if cleaned.ends_with(PART_SUFFIX) {
        cleaned.push_str(".txt");
    }
    // Limite de longueur, sans couper un caractère.
    while cleaned.len() > 180 {
        cleaned.pop();
    }
    cleaned
}

fn part_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(PART_SUFFIX);
    target.with_file_name(name)
}

/// « nom (n).ext »
fn numbered(path: &Path, n: u32) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = match path.extension() {
        Some(ext) => format!("{stem} ({n}).{}", ext.to_string_lossy()),
        None => format!("{stem} ({n})"),
    };
    path.with_file_name(name)
}

/// Premier nom libre : « nom.ext », puis « nom (1).ext », « nom (2).ext »…
fn unique_target(dir: &Path, wanted: &Path) -> PathBuf {
    let base = dir.join(wanted.file_name().unwrap_or_default());
    let free = |p: &Path| !p.exists() && !part_path(p).exists();
    if free(&base) {
        return base;
    }
    (1..)
        .map(|n| numbered(&base, n))
        .find(|p| free(p))
        .expect("un nom finit par être libre")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(sanitize_name("rapport.pdf"), "rapport.pdf");
        assert_eq!(sanitize_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_name("C:\\Users\\a\\b?.txt"), "b_.txt");
        assert_eq!(sanitize_name("..."), "fichier");
        assert_eq!(sanitize_name("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_name("com1"), "_com1");
        assert_eq!(sanitize_name("x.synkeus-part"), "x.synkeus-part.txt");
        assert_eq!(sanitize_name("été à l'école.odt"), "été à l'école.odt");
        assert!(sanitize_name(&"é".repeat(300)).len() <= 180);
    }

    #[test]
    fn unique_names() {
        let dir = std::env::temp_dir().join(format!("synkeus-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wanted = dir.join("a.txt");
        assert_eq!(unique_target(&dir, &wanted), dir.join("a.txt"));
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        assert_eq!(unique_target(&dir, &wanted), dir.join("a (1).txt"));
        std::fs::write(dir.join("a (1).txt.synkeus-part"), "x").unwrap();
        assert_eq!(unique_target(&dir, &wanted), dir.join("a (2).txt"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
