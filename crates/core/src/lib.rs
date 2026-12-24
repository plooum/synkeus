//! Cœur du client Synkeus, indépendant de l'interface graphique.
//!
//! [`Core`] maintient la connexion au serveur (avec reconnexion automatique),
//! gère les demandes de prise en main et les sessions. L'interface reçoit
//! des [`Event`] et les images de l'écran distant par deux rappels.
//!
//! Pendant une session, les deux appareils peuvent aussi discuter, s'envoyer
//! des fichiers et partager leur presse-papier.
//!
//! Un hôte peut être contrôlé par plusieurs personnes à la fois (si le
//! serveur le permet) : chacune négocie ses propres clés, a sa couleur, et
//! voit le pointeur des autres.

pub mod access;
mod clipboard;
pub mod config;
pub mod contacts;
pub mod files;
mod host;
pub mod net;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::Result;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use synkeus_proto::{
    BIN_FILE_END, BIN_FILE_OFFER, BIN_FRAME_H264, BIN_FRAME_JPEG, ClientMsg, Controller, EndReason, ErrorCode,
    FEATURE_MULTI_VIEWER, FileMsg, H264_KEYFRAME, Handshake, MAX_CHAT_LEN, MAX_CLIPBOARD_LEN, MAX_VIEWERS,
    PROTOCOL_VERSION, PeerEnvelope, PeerMsg, RefuseReason, Role, ServerMsg,
};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

pub use config::Config;
pub use contacts::{AddressBook, BookEdit};
pub use synkeus_proto::{format_id, normalize_id};

use crate::clipboard::ClipboardSync;
use crate::files::Transfers;
use crate::host::HostSession;
use crate::net::ConnectError;
use synkeus_e2e::{Cipher, Established, HostHandshake, ViewerHandshake};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ServerStatus {
    Disconnected,
    Connecting,
    Connected,
    /// Échec ; une nouvelle tentative est programmée si `retrying`.
    Error,
}

/// Événements transmis à l'interface.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    ServerStatus {
        status: ServerStatus,
        message: Option<String>,
        retrying: bool,
    },
    /// Numéro attribué par le serveur.
    Registered {
        id: String,
    },
    /// Certificat du serveur non reconnu : à approuver après vérification.
    CertificateUntrusted {
        server: String,
        fingerprint: String,
        /// Empreinte approuvée auparavant pour ce serveur, si elle a changé.
        previous: Option<String>,
    },
    /// Demande entrante, à accepter ou refuser. `sas` : code de sécurité à
    /// comparer avec celui affiché chez le demandeur.
    IncomingRequest {
        request_id: u64,
        from_id: String,
        /// Nom que le demandeur se donne (vide s'il n'en annonce pas).
        from_name: String,
        sas: String,
    },
    IncomingCancelled {
        request_id: u64,
    },
    /// Accès sans surveillance accordé automatiquement.
    UnattendedAccepted {
        from_id: String,
        from_name: String,
    },
    /// Demande sortante : chiffrement négocié, en attente de la réponse.
    RequestSecured {
        sas: String,
    },
    ConnectRefused {
        message: String,
    },
    SessionStarted {
        role: Role,
        peer_id: String,
        /// Nom que le pair se donne (vide s'il n'en annonce pas).
        peer_name: String,
        sas: String,
    },
    /// Le carnet d'adresses a changé.
    AddressBook {
        book: AddressBook,
    },
    SessionEnded {
        message: String,
    },
    ScreenInfo {
        width: u32,
        height: u32,
    },
    HostError {
        message: String,
    },
    /// Hôte : un contrôleur a déplacé son pointeur ou cliqué (position
    /// normalisée sur l'écran partagé), pour le montrer à la personne assise
    /// devant l'hôte, à sa couleur (`#rrggbb`).
    ControllerPointer {
        peer_id: String,
        /// Son nom (ou son numéro), affiché sous la flèche.
        name: String,
        color: String,
        x: f32,
        y: f32,
        click: bool,
    },
    /// Les personnes qui contrôlent l'hôte. Hôte (`you` vide) : à chaque
    /// arrivée ou départ. Contrôleur (`you` : son numéro) : envoyé par
    /// l'hôte, aussi quand un pointeur bouge, pour afficher ceux des autres.
    Controllers {
        you: String,
        list: Vec<ControllerView>,
    },
    /// Curseur de l'hôte (position normalisée, forme déjà reçue).
    Cursor {
        x: f32,
        y: f32,
        visible: bool,
        shape: u32,
    },
    /// Forme de curseur de l'hôte (RGBA en base64).
    CursorShape {
        id: u32,
        width: u32,
        height: u32,
        hot_x: u32,
        hot_y: u32,
        rgba: String,
    },
    /// Information ou erreur non bloquante à afficher.
    Notice {
        message: String,
    },
    /// Message de chat, envoyé (`from_me`) ou reçu. `from` : qui l'a écrit,
    /// quand la session compte plusieurs contrôleurs (vide sinon).
    ChatMessage {
        from_me: bool,
        text: String,
        from: String,
    },
    /// Le presse-papier local a reçu le contenu copié sur l'autre appareil.
    ClipboardReceived {
        chars: usize,
    },
    /// Début d'un transfert de fichier. `id` est propre à chaque sens (`incoming`).
    TransferStarted {
        id: u64,
        incoming: bool,
        name: String,
        size: u64,
    },
    TransferProgress {
        id: u64,
        incoming: bool,
        done: u64,
    },
    /// Transfert terminé ; `path` est le fichier reçu ou envoyé.
    TransferDone {
        id: u64,
        incoming: bool,
        path: String,
    },
    TransferFailed {
        id: u64,
        incoming: bool,
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SessionInfo {
    pub role: Option<Role>,
    /// Le pair (hôte : le premier contrôleur arrivé).
    pub peer_id: String,
    pub peer_name: String,
    /// Code de sécurité de la session (chiffrement de bout en bout).
    pub sas: String,
    /// Hôte : tous les contrôleurs.
    pub controllers: Vec<ControllerView>,
}

/// Une personne qui contrôle l'hôte.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ControllerView {
    pub id: String,
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    /// Hôte : code de sécurité de sa session (vide chez les contrôleurs).
    pub sas: String,
    /// Dernière position de son pointeur (normalisée).
    pub pointer: Option<(f32, f32)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IncomingInfo {
    pub request_id: u64,
    pub from_id: String,
    pub from_name: String,
    pub sas: String,
}

/// État courant, pour (re)construire l'interface à tout moment.
#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub status: ServerStatus,
    pub status_message: Option<String>,
    /// Une nouvelle tentative de connexion est programmée.
    pub retrying: bool,
    pub my_id: Option<String>,
    pub session: Option<SessionInfo>,
    pub incoming: Option<IncomingInfo>,
    pub outgoing: Option<String>,
    /// Code de sécurité de la demande sortante, une fois le chiffrement négocié.
    pub outgoing_sas: Option<String>,
    /// Certificat en attente d'approbation (voir [`Event::CertificateUntrusted`]).
    pub certificate: Option<CertificatePrompt>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CertificatePrompt {
    pub server: String,
    pub fingerprint: String,
    pub previous: Option<String>,
}

type EventFn = Box<dyn Fn(Event) + Send + Sync>;
type FrameFn = Box<dyn Fn(Bytes) + Send + Sync>;

pub(crate) struct Shared {
    dir: PathBuf,
    config: Mutex<Config>,
    /// Mot de passe du serveur saisi, tant que sa clé n'est pas obtenue.
    /// Jamais écrit sur le disque.
    typed_password: Mutex<Option<String>>,
    /// L'utilisateur sait que ce mot de passe ne sera pas enregistré.
    unsaved_notice: AtomicBool,
    /// Réglage « presse-papier partagé », lu en continu pendant la session.
    share_clipboard: Arc<AtomicBool>,
    snapshot: Mutex<Snapshot>,
    book: Mutex<AddressBook>,
    lockout: Mutex<access::Lockout>,
    /// Formats vidéo que l'interface sait décoder (« h264 »).
    video_codecs: Mutex<Vec<String>>,
    on_event: EventFn,
    on_frame: FrameFn,
}

impl Shared {
    /// Applique `f` au carnet ; enregistre et annonce le résultat s'il réussit.
    fn change_book(&self, f: impl FnOnce(&mut AddressBook) -> Result<()>) -> Result<AddressBook> {
        let mut book = lock(&self.book);
        let mut next = book.clone();
        f(&mut next)?;
        if next != *book {
            contacts::save(&self.dir, &next)?;
            *book = next.clone();
            drop(book);
            self.emit(Event::AddressBook { book: next.clone() });
        }
        Ok(next)
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn update_config(&self, f: impl FnOnce(&mut Config)) -> Result<Config> {
        let mut cfg = lock(&self.config);
        let mut next = cfg.clone();
        f(&mut next);
        config::save(&self.dir, &next)?;
        *cfg = next.clone();
        Ok(next)
    }

    /// Mot de passe du serveur en clair : saisi, ou laissé par une ancienne version.
    fn clear_password(&self) -> Option<String> {
        let typed = lock(&self.typed_password).clone();
        typed.or_else(|| Some(lock(&self.config).server_password.clone()).filter(|p| !p.is_empty()))
    }

    /// Connexion acceptée avec `password` : garde à sa place la clé qui en
    /// est tirée (voir `password_salt` dans [`ServerMsg::Welcome`]).
    async fn save_server_key(&self, password: String, salt: Option<String>) {
        let Some(salt) = salt else {
            let typed = lock(&self.typed_password).is_some();
            if typed && !self.unsaved_notice.swap(true, Ordering::Relaxed) {
                self.emit(Event::Notice {
                    message: "Mot de passe du serveur non enregistré : il faudrait l'écrire en clair, faute d'un serveur à jour. Il sera redemandé au prochain lancement.".into(),
                });
            }
            return;
        };
        let key = if salt.is_empty() {
            // Serveur sans mot de passe : rien à garder.
            String::new()
        } else {
            let given = password.clone();
            match tokio::task::spawn_blocking(move || synkeus_proto::password::client_key(&given, &salt)).await {
                Ok(Some(key)) => key,
                _ => return tracing::warn!("clé du serveur : sel invalide"),
            }
        };
        // Remplacé entre-temps par une nouvelle saisie : ne rien enregistrer.
        if self.clear_password().as_deref() != Some(password.as_str()) {
            return;
        }
        let saved = self.update_config(|c| {
            c.server_key = key;
            c.server_password.clear();
        });
        match saved {
            Ok(_) => *lock(&self.typed_password) = None,
            Err(e) => tracing::warn!("clé du serveur non enregistrée : {e:#}"),
        }
    }

    pub(crate) fn emit(&self, event: Event) {
        (self.on_event)(event)
    }

    fn status(&self, status: ServerStatus, message: Option<String>, retrying: bool) {
        {
            let mut s = lock(&self.snapshot);
            s.status = status;
            s.status_message = message.clone();
            s.retrying = retrying;
        }
        self.emit(Event::ServerStatus {
            status,
            message,
            retrying,
        });
    }
}

enum Command {
    Connect,
    Disconnect,
    Conn(ConnCmd),
}

/// Ordres transmis à la connexion en cours.
enum ConnCmd {
    Msg(ClientMsg),
    Request {
        target: String,
        password: Option<String>,
    },
    Peer(PeerMsg),
    Chat(String),
    SendFile(PathBuf),
    CancelTransfer {
        id: u64,
        incoming: bool,
    },
    /// L'interface n'a pas pu décoder une image : demander une image clé.
    Keyframe,
}

/// Client Synkeus. Toutes les méthodes sont non bloquantes.
pub struct Core {
    shared: Arc<Shared>,
    cmd_tx: mpsc::UnboundedSender<Command>,
    _runtime: tokio::runtime::Runtime,
}

impl Core {
    /// Démarre le client avec la configuration de `dir`.
    pub fn start(
        dir: PathBuf,
        on_event: impl Fn(Event) + Send + Sync + 'static,
        on_frame: impl Fn(Bytes) + Send + Sync + 'static,
    ) -> Result<Self> {
        let config = config::load(&dir)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("synkeus-core")
            .enable_all()
            .build()?;
        let book = contacts::load(&dir);
        let shared = Arc::new(Shared {
            dir,
            book: Mutex::new(book),
            share_clipboard: Arc::new(AtomicBool::new(config.share_clipboard)),
            config: Mutex::new(config),
            typed_password: Mutex::new(None),
            unsaved_notice: AtomicBool::new(false),
            snapshot: Mutex::new(Snapshot {
                status: ServerStatus::Disconnected,
                status_message: None,
                retrying: false,
                my_id: None,
                session: None,
                incoming: None,
                outgoing: None,
                outgoing_sas: None,
                certificate: None,
            }),
            lockout: Mutex::new(access::Lockout::default()),
            video_codecs: Mutex::new(Vec::new()),
            on_event: Box::new(on_event),
            on_frame: Box::new(on_frame),
        });
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        runtime.spawn(supervisor(shared.clone(), cmd_rx));
        Ok(Self {
            shared,
            cmd_tx,
            _runtime: runtime,
        })
    }

    pub fn config(&self) -> Config {
        lock(&self.shared.config).clone()
    }

    /// Modifie et enregistre la configuration.
    pub fn update_config(&self, f: impl FnOnce(&mut Config)) -> Result<Config> {
        self.shared.update_config(f)
    }

    /// Choisit le serveur. `password` vide : garder celui déjà enregistré,
    /// sauf si l'adresse change (il n'est jamais envoyé à un autre serveur).
    pub fn set_server(&self, address: &str, password: &str, auto_connect: bool) -> Result<()> {
        let key = |a: &str| net::parse_address(a).map(|a| a.key).ok();
        let changed = key(address) != key(&self.config().server_address);
        let replace = changed || !password.is_empty();
        self.update_config(|c| {
            c.server_address = address.trim().to_string();
            c.auto_connect = auto_connect;
            if replace {
                c.server_key.clear();
                c.server_password.clear();
            }
        })?;
        if replace {
            *lock(&self.shared.typed_password) = Some(password.to_string()).filter(|p| !p.is_empty());
            self.shared.unsaved_notice.store(false, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Le mot de passe du serveur n'est connu qu'en clair : sa clé n'a pas
    /// (encore) été obtenue.
    pub fn server_password_is_clear(&self) -> bool {
        self.shared.clear_password().is_some()
    }

    /// Nom de cet appareil (vide : nom de l'ordinateur).
    pub fn set_device_name(&self, name: &str) -> Result<()> {
        let name = synkeus_proto::clean_name(name);
        self.update_config(|c| c.device_name = name)?;
        Ok(())
    }

    pub fn address_book(&self) -> AddressBook {
        lock(&self.shared.book).clone()
    }

    /// Modifie le carnet d'adresses et l'enregistre.
    pub fn edit_address_book(&self, edit: BookEdit) -> Result<AddressBook> {
        self.shared.change_book(|b| b.apply(edit))
    }

    pub fn snapshot(&self) -> Snapshot {
        lock(&self.shared.snapshot).clone()
    }

    /// Active ou désactive l'accès sans surveillance. Un mot de passe d'au
    /// moins 8 caractères est obligatoire pour l'activer la première fois.
    pub fn set_unattended(&self, enabled: bool, password: Option<&str>) -> Result<()> {
        let hash = match password.filter(|p| !p.is_empty()) {
            Some(p) if p.chars().count() < access::MIN_PASSWORD_LEN => {
                anyhow::bail!(
                    "le mot de passe doit contenir au moins {} caractères",
                    access::MIN_PASSWORD_LEN
                )
            }
            Some(p) => Some(access::hash_password(p)?),
            None => None,
        };
        if enabled && hash.is_none() && self.config().unattended_password_hash.is_empty() {
            anyhow::bail!("choisissez un mot de passe pour l'accès sans surveillance");
        }
        self.update_config(|c| {
            c.unattended = enabled;
            if let Some(h) = hash {
                c.unattended_password_hash = h;
            }
        })?;
        lock(&self.shared.lockout).reset();
        Ok(())
    }

    /// Approuve le certificat du serveur actuel, puis se reconnecte.
    pub fn trust_certificate(&self, fingerprint: &str) -> Result<()> {
        let addr = net::parse_address(&self.config().server_address).map_err(anyhow::Error::msg)?;
        self.update_config(|c| {
            c.trusted_certificates.insert(addr.key.clone(), fingerprint.to_string());
        })?;
        self.connect_server();
        Ok(())
    }

    pub fn connect_server(&self) {
        let _ = self.cmd_tx.send(Command::Connect);
    }

    pub fn disconnect_server(&self) {
        let _ = self.cmd_tx.send(Command::Disconnect);
    }

    /// Demande à prendre la main sur l'appareil `target_id`.
    pub fn request_session(&self, target_id: &str, access_password: Option<String>) {
        let target = normalize_id(target_id);
        {
            let mut s = lock(&self.shared.snapshot);
            s.outgoing = Some(target.clone());
            s.outgoing_sas = None;
        }
        let _ = self.update_config(|c| c.last_remote_id = target.clone());
        self.conn(ConnCmd::Request {
            target,
            password: access_password.filter(|p| !p.is_empty()),
        });
    }

    pub fn cancel_request(&self) {
        lock(&self.shared.snapshot).outgoing = None;
        self.send(ClientMsg::CancelRequest);
    }

    /// Réponse de l'utilisateur à une demande entrante.
    pub fn respond(&self, request_id: u64, accept: bool) {
        lock(&self.shared.snapshot).incoming = None;
        let reason = (!accept).then_some(RefuseReason::Declined);
        self.send(ClientMsg::ConnectResponse {
            request_id,
            accepted: accept,
            reason,
        });
    }

    /// Refuse une demande entrante pour une raison précise.
    pub fn refuse(&self, request_id: u64, reason: RefuseReason) {
        lock(&self.shared.snapshot).incoming = None;
        self.send(refuse(request_id, reason));
    }

    /// Met fin à la session (hôte : pour tous les contrôleurs).
    pub fn end_session(&self) {
        self.send(ClientMsg::EndSession { peer: None });
    }

    /// Hôte : déconnecte un seul contrôleur.
    pub fn end_controller(&self, peer_id: &str) {
        self.send(ClientMsg::EndSession {
            peer: Some(peer_id.to_string()),
        });
    }

    /// Événement souris ou clavier du contrôleur vers l'hôte.
    pub fn send_input(&self, msg: PeerMsg) {
        let is_viewer = lock(&self.shared.snapshot)
            .session
            .as_ref()
            .is_some_and(|s| s.role == Some(Role::Viewer));
        if is_viewer {
            self.conn(ConnCmd::Peer(msg));
        }
    }

    /// Envoie un message de chat au pair de la session.
    pub fn send_chat(&self, text: &str) {
        let text = text.trim();
        if !text.is_empty() {
            self.conn(ConnCmd::Chat(text.chars().take(MAX_CHAT_LEN).collect()));
        }
    }

    /// Envoie un fichier au pair de la session.
    pub fn send_file(&self, path: PathBuf) {
        self.conn(ConnCmd::SendFile(path));
    }

    pub fn cancel_transfer(&self, id: u64, incoming: bool) {
        self.conn(ConnCmd::CancelTransfer { id, incoming });
    }

    /// Active ou désactive le presse-papier partagé (effet immédiat).
    pub fn set_share_clipboard(&self, enabled: bool) -> Result<()> {
        self.update_config(|c| c.share_clipboard = enabled)?;
        self.shared.share_clipboard.store(enabled, Ordering::Relaxed);
        Ok(())
    }

    /// Formats vidéo que l'interface sait décoder (« h264 »), annoncés à
    /// l'hôte au début de chaque session. Sans cela, l'hôte envoie du JPEG.
    pub fn set_video_decoders(&self, codecs: Vec<String>) {
        *lock(&self.shared.video_codecs) = codecs;
    }

    /// L'interface n'a pas pu décoder l'image H.264 reçue.
    pub fn request_keyframe(&self) {
        self.conn(ConnCmd::Keyframe);
    }

    /// Dossier où sont enregistrés les fichiers reçus.
    pub fn download_dir(&self) -> PathBuf {
        download_dir(&self.config())
    }

    fn send(&self, msg: ClientMsg) {
        self.conn(ConnCmd::Msg(msg));
    }

    fn conn(&self, cmd: ConnCmd) {
        let _ = self.cmd_tx.send(Command::Conn(cmd));
    }
}

fn download_dir(cfg: &Config) -> PathBuf {
    match cfg.download_dir.trim() {
        "" => files::default_download_dir(),
        dir => PathBuf::from(dir),
    }
}

async fn supervisor(shared: Arc<Shared>, mut cmd_rx: mpsc::UnboundedReceiver<Command>) {
    let mut conn: Option<(tokio::task::JoinHandle<()>, mpsc::Sender<ConnCmd>)> = None;
    let stop = |conn: &mut Option<(tokio::task::JoinHandle<()>, mpsc::Sender<ConnCmd>)>| {
        if let Some((task, _)) = conn.take() {
            // Abandonner la tâche arrête aussi une éventuelle session hôte.
            task.abort();
        }
    };
    while let Some(cmd) = cmd_rx.recv().await {
        match cmd {
            Command::Connect => {
                stop(&mut conn);
                lock(&shared.snapshot).certificate = None;
                reset_session(&shared, None);
                let (tx, rx) = mpsc::channel(512);
                conn = Some((tokio::spawn(connection_loop(shared.clone(), rx)), tx));
            }
            Command::Disconnect => {
                stop(&mut conn);
                reset_session(&shared, None);
                lock(&shared.snapshot).my_id = None;
                shared.status(ServerStatus::Disconnected, None, false);
            }
            Command::Conn(cmd) => match &conn {
                Some((_, tx)) if lock(&shared.snapshot).status == ServerStatus::Connected => {
                    if tx.try_send(cmd).is_err() {
                        tracing::warn!("file d'envoi pleine, message abandonné");
                    }
                }
                _ => {
                    if !matches!(cmd, ConnCmd::Peer(_)) {
                        lock(&shared.snapshot).outgoing = None;
                        shared.emit(Event::Notice {
                            message: "Non connecté au serveur.".into(),
                        });
                    }
                }
            },
        }
    }
}

/// Oublie la session et les demandes en cours (déconnexion).
fn reset_session(shared: &Shared, message: Option<&str>) {
    let had_session = {
        let mut s = lock(&shared.snapshot);
        let had = s.session.take().is_some();
        if let Some(IncomingInfo { request_id, .. }) = s.incoming.take() {
            drop(s);
            shared.emit(Event::IncomingCancelled { request_id });
            s = lock(&shared.snapshot);
        }
        s.outgoing = None;
        had
    };
    if had_session {
        shared.emit(Event::SessionEnded {
            message: message.unwrap_or("Session terminée.").into(),
        });
    }
}

enum Stop {
    /// Erreur définitive : pas de reconnexion automatique.
    Fatal(String),
    Untrusted(String),
    /// Erreur passagère : nouvelle tentative.
    Retry(String),
}

async fn connection_loop(shared: Arc<Shared>, mut rx: mpsc::Receiver<ConnCmd>) {
    let mut delay = Duration::from_secs(1);
    loop {
        shared.status(ServerStatus::Connecting, None, false);
        let mut registered = false;
        let stop = run_connection(&shared, &mut rx, &mut registered).await;
        reset_session(&shared, Some("Connexion au serveur perdue."));
        lock(&shared.snapshot).my_id = None;
        if registered {
            delay = Duration::from_secs(1);
        }
        match stop {
            Stop::Fatal(message) => return shared.status(ServerStatus::Error, Some(message), false),
            Stop::Untrusted(fingerprint) => {
                let cfg = lock(&shared.config).clone();
                let server = net::parse_address(&cfg.server_address)
                    .map(|a| a.key)
                    .unwrap_or_default();
                let previous = cfg.trusted_certificates.get(&server).cloned();
                lock(&shared.snapshot).certificate = Some(CertificatePrompt {
                    server: server.clone(),
                    fingerprint: fingerprint.clone(),
                    previous: previous.clone(),
                });
                shared.status(
                    ServerStatus::Error,
                    Some("Certificat du serveur non reconnu.".into()),
                    false,
                );
                return shared.emit(Event::CertificateUntrusted {
                    server,
                    fingerprint,
                    previous,
                });
            }
            Stop::Retry(message) => {
                let secs = delay.as_secs();
                shared.status(
                    ServerStatus::Error,
                    Some(format!("{message} Nouvel essai dans {secs} s.")),
                    true,
                );
            }
        }
        // Les messages envoyés pendant la coupure sont abandonnés.
        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => break,
                msg = rx.recv() => if msg.is_none() { return },
            }
        }
        delay = (delay * 2).min(Duration::from_secs(30));
    }
}

/// Mot de passe saisi, mais réponse sans défi : continuer sans lui
/// permettrait au serveur de se faire passer pour l'hôte.
const PASSWORD_NOT_OFFERED: &str = "Demande annulée : l'appareil distant n'a pas demandé le mot de passe d'accès (accès sans surveillance désactivé, ou réponse modifiée en route). Pour demander l'accord de la personne, laissez ce champ vide et comparez le code de sécurité.";

fn refuse_message(reason: RefuseReason) -> &'static str {
    match reason {
        RefuseReason::Offline => "Cet appareil n'est pas connecté au serveur.",
        RefuseReason::Busy => "Cet appareil est déjà en session ou en attente d'une réponse.",
        RefuseReason::Declined => "La demande a été refusée.",
        RefuseReason::WrongPassword => "Mot de passe d'accès incorrect.",
        RefuseReason::Timeout => "Personne n'a répondu à la demande.",
        RefuseReason::SelfConnect => "Vous ne pouvez pas prendre la main sur votre propre appareil.",
        RefuseReason::TooManyAttempts => "Trop de tentatives : l'accès sans surveillance est suspendu 10 minutes.",
        RefuseReason::HandshakeFailed => "Le chiffrement de bout en bout n'a pas pu être établi.",
        RefuseReason::PasswordRequired => {
            "Cet appareil n'accepte que l'accès sans surveillance : saisissez son mot de passe d'accès."
        }
    }
}

fn error_message(code: ErrorCode, message: &str) -> String {
    match code {
        ErrorCode::BadServerPassword => "Mot de passe du serveur incorrect.".into(),
        ErrorCode::ProtocolMismatch => format!("Version incompatible avec le serveur : {message}."),
        ErrorCode::IdSpaceFull => "Le serveur n'a plus de numéro disponible.".into(),
        ErrorCode::Replaced => "Cet appareil s'est connecté depuis une autre fenêtre SynKeus.".into(),
        ErrorCode::RateLimited => "Patientez quelques secondes avant une nouvelle demande.".into(),
        _ => format!("Erreur du serveur : {message}."),
    }
}

async fn run_connection(shared: &Arc<Shared>, rx: &mut mpsc::Receiver<ConnCmd>, registered: &mut bool) -> Stop {
    let cfg = lock(&shared.config).clone();
    let addr = match net::parse_address(&cfg.server_address) {
        Ok(a) => a,
        Err(e) => return Stop::Fatal(e),
    };
    let clear_password = shared.clear_password();
    let pinned = cfg.trusted_certificates.get(&addr.key).cloned();
    let ws = match net::connect(&addr, pinned).await {
        Ok(ws) => ws,
        Err(ConnectError::Untrusted { fingerprint }) => return Stop::Untrusted(fingerprint),
        Err(ConnectError::Other(e)) => return Stop::Retry(format!("{e}.")),
    };
    let (mut sink, mut stream) = ws.split();

    let hello = ClientMsg::Hello {
        protocol: PROTOCOL_VERSION,
        device_key: cfg.device_key.clone(),
        server_password: clear_password
            .clone()
            .or(Some(cfg.server_key.clone()))
            .filter(|p| !p.is_empty()),
        client_version: env!("CARGO_PKG_VERSION").into(),
        name: Some(cfg.device_name()),
        features: vec![FEATURE_MULTI_VIEWER.into()],
    };
    if sink.send(text(&hello)).await.is_err() {
        return Stop::Retry("Connexion interrompue.".into());
    }

    // Files d'envoi : images de l'écran (abandonnées si le réseau sature),
    // messages au pair, et fichiers (l'expéditeur attend qu'il y ait de la place).
    let (frame_tx, mut frame_rx) = mpsc::channel::<Bytes>(2);
    let (peer_tx, mut peer_rx) = mpsc::unbounded_channel::<PeerMsg>();
    let (file_tx, mut file_rx) = mpsc::channel::<Message>(4);
    let mut conn = Conn {
        shared: shared.clone(),
        clear_password,
        frame_tx,
        peer_tx,
        file_tx,
        session: None,
        outgoing: None,
        incoming: None,
        outbox: Vec::new(),
        routed: false,
    };
    let mut ping = tokio::time::interval(Duration::from_secs(20));
    ping.tick().await;
    // Hôte : les pointeurs des contrôleurs sont envoyés aux autres à ce rythme au plus.
    let mut pointers = tokio::time::interval(POINTERS_EVERY);
    pointers.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_seen = tokio::time::Instant::now();

    loop {
        // Sans priorité fixe : un gros transfert de fichier ne doit bloquer
        // ni l'écran, ni la lecture des messages reçus.
        tokio::select! {
            cmd = rx.recv() => match cmd {
                Some(cmd) => conn.command(cmd),
                None => return Stop::Fatal("Arrêt.".into()),
            },
            Some(p) = peer_rx.recv() => conn.send_peer(&p),
            Some(frame) = frame_rx.recv() => conn.send_binary(&frame),
            Some(Message::Binary(m)) = file_rx.recv() => conn.send_binary(&m),
            incoming = stream.next() => {
                last_seen = tokio::time::Instant::now();
                let msg = match incoming {
                    Some(Ok(m)) => m,
                    Some(Err(e)) => return Stop::Retry(format!("Connexion perdue : {e}.")),
                    None => return Stop::Retry("Le serveur a fermé la connexion.".into()),
                };
                match msg {
                    Message::Text(t) => {
                        if let Ok(server_msg) = serde_json::from_str::<ServerMsg>(&t)
                            && let Err(stop) = conn.server_msg(server_msg, registered).await
                        {
                            return stop;
                        }
                    }
                    Message::Binary(data) => conn.binary(data).await,
                    Message::Close(_) => return Stop::Retry("Le serveur a fermé la connexion.".into()),
                    _ => {}
                }
            }
            _ = pointers.tick() => conn.flush_pointers(),
            _ = ping.tick() => {
                if last_seen.elapsed() > Duration::from_secs(60) {
                    return Stop::Retry("Le serveur ne répond plus.".into());
                }
                conn.outbox.push(Message::Ping(Bytes::new()));
            }
        }
        if conn.outbox.is_empty() {
            continue;
        }
        for m in std::mem::take(&mut conn.outbox) {
            if sink.feed(m).await.is_err() {
                return Stop::Retry("Connexion perdue.".into());
            }
        }
        if sink.flush().await.is_err() {
            return Stop::Retry("Connexion perdue.".into());
        }
    }
}

fn text(msg: &ClientMsg) -> Message {
    Message::text(serde_json::to_string(msg).expect("sérialisable"))
}

/// Rythme maximal d'envoi des pointeurs des contrôleurs aux autres.
const POINTERS_EVERY: Duration = Duration::from_millis(60);
/// Formes de curseur gardées pour les contrôleurs qui arrivent en cours de session.
const MAX_REPLAYED_SHAPES: usize = 256;

/// Session en cours. L'abandonner arrête la capture, le presse-papier
/// partagé et les transferts.
struct Session {
    role: Role,
    /// Les pairs, par numéro : l'hôte (contrôleur), ou les contrôleurs (hôte).
    peers: BTreeMap<String, Peer>,
    /// Hôte : le serveur aiguille les messages (plusieurs contrôleurs).
    addressed: bool,
    host: Option<HostSession>,
    _clipboard: ClipboardSync,
    clipboard_tx: ClipboardSyncHandle,
    transfers: Transfers,
    video: VideoReceiver,
    /// Hôte : ce que reçoit un contrôleur qui arrive en cours de session.
    replay: Replay,
    /// Hôte : correspondance des numéros de fichiers des contrôleurs.
    files: FileRoutes,
    /// Hôte : un pointeur a bougé depuis le dernier envoi aux contrôleurs.
    pointers_moved: bool,
}

/// Un pair de la session.
struct Peer {
    cipher: Cipher,
    name: String,
    sas: String,
    /// Hôte : place du contrôleur, qui fixe sa couleur.
    slot: usize,
    /// Hôte : formats annoncés par le contrôleur (H.264, curseur). Tant
    /// qu'il ne les a pas annoncés, il ne reçoit pas d'image.
    video: Option<(bool, bool)>,
    /// Hôte : dernière position de son pointeur.
    pointer: Option<(f32, f32)>,
    /// Hôte : son nom a été donné à sa flèche sur l'écran.
    named: bool,
}

impl Peer {
    fn label(&self, id: &str) -> String {
        if self.name.is_empty() {
            format_id(id)
        } else {
            self.name.clone()
        }
    }
}

/// Hôte : derniers messages d'état de l'écran, rejoués à l'arrivée d'un contrôleur.
#[derive(Default)]
struct Replay {
    screen: Option<PeerMsg>,
    cursor: Option<PeerMsg>,
    shapes: Vec<PeerMsg>,
}

/// Hôte : les numéros de fichiers sont propres à chaque expéditeur. Ceux des
/// contrôleurs sont renumérotés pour ne jamais se mélanger.
#[derive(Default)]
struct FileRoutes {
    next: u64,
    /// Numéro local → (contrôleur, son numéro).
    incoming: HashMap<u64, (String, u64)>,
    by_remote: HashMap<(String, u64), u64>,
    /// Fichiers envoyés par l'hôte en cours, et les contrôleurs qui ne les
    /// reçoivent pas (refusés, ou arrivés après le début).
    outgoing: HashMap<u64, HashSet<String>>,
}

impl FileRoutes {
    fn local(&mut self, peer: &str, remote: u64) -> u64 {
        self.next += 1;
        self.incoming.insert(self.next, (peer.to_string(), remote));
        self.by_remote.insert((peer.to_string(), remote), self.next);
        self.next
    }

    fn find(&self, peer: &str, remote: u64) -> Option<u64> {
        self.by_remote.get(&(peer.to_string(), remote)).copied()
    }

    /// Oublie un contrôleur : ses envois en cours (à annuler) et ses refus.
    fn forget(&mut self, peer: &str) -> Vec<u64> {
        let gone: Vec<u64> = self
            .incoming
            .iter()
            .filter(|(_, (p, _))| p == peer)
            .map(|(l, _)| *l)
            .collect();
        for l in &gone {
            if let Some(key) = self.incoming.remove(l) {
                self.by_remote.remove(&key);
            }
        }
        for skipped in self.outgoing.values_mut() {
            skipped.remove(peer);
        }
        gone
    }
}

/// Numéro d'un fichier dans un message binaire de fichier.
fn file_id(data: &[u8]) -> Option<(u8, u64)> {
    let (&kind, rest) = data.split_first()?;
    let id = rest.first_chunk::<8>()?;
    matches!(kind, synkeus_proto::BIN_FILE_OFFER..=synkeus_proto::BIN_FILE_END).then(|| (kind, u64::from_be_bytes(*id)))
}

/// Message chiffré pour un pair ; `to` : destinataire indiqué au serveur.
fn sealed_text(peer: &mut Peer, to: Option<&str>, msg: &PeerMsg) -> Message {
    let json = serde_json::to_vec(msg).expect("sérialisable");
    text(&ClientMsg::Peer {
        msg: PeerEnvelope::Sealed(peer.cipher.seal_text(&json)).to_value(),
        to: to.map(String::from),
    })
}

/// Message binaire chiffré pour un pair, adressé s'il le faut.
fn sealed_binary(peer: &mut Peer, to: Option<&str>, data: &[u8]) -> Message {
    let sealed = peer.cipher.seal_binary(data);
    Message::Binary(match to {
        Some(id) => synkeus_proto::route(id, &sealed).into(),
        None => sealed.into(),
    })
}

/// Contrôleur : continuité des images H.264. Après une image perdue, les
/// suivantes sont ignorées jusqu'à la prochaine image clé.
#[derive(Default)]
struct VideoReceiver {
    expected: Option<u32>,
    need_key: bool,
    last_request: Option<std::time::Instant>,
}

impl VideoReceiver {
    /// L'image peut-elle être décodée ?
    fn accept(&mut self, key: bool, seq: u32) -> bool {
        if key || (!self.need_key && self.expected == Some(seq)) {
            self.need_key = false;
            self.expected = Some(seq.wrapping_add(1));
            true
        } else {
            self.need_key = true;
            false
        }
    }

    /// Faut-il (re)demander une image clé ? Au plus deux fois par seconde.
    fn should_request(&mut self) -> bool {
        let now = std::time::Instant::now();
        if self
            .last_request
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(500))
        {
            return false;
        }
        self.last_request = Some(now);
        true
    }
}

/// Accès au presse-papier de la session (séparé pour l'emprunt).
type ClipboardSyncHandle = std::sync::mpsc::Sender<String>;

/// État d'une connexion établie avec le serveur.
struct Conn {
    /// Mot de passe du serveur envoyé en clair à la connexion.
    clear_password: Option<String>,
    shared: Arc<Shared>,
    frame_tx: mpsc::Sender<Bytes>,
    peer_tx: mpsc::UnboundedSender<PeerMsg>,
    file_tx: mpsc::Sender<Message>,
    session: Option<Session>,
    /// Demande sortante en cours (contrôleur).
    outgoing: Option<OutgoingReq>,
    /// Demande entrante en cours (hôte).
    incoming: Option<IncomingReq>,
    /// Messages à envoyer au serveur, dans l'ordre.
    outbox: Vec<Message>,
    /// Le serveur aiguille les messages d'un hôte à plusieurs contrôleurs.
    routed: bool,
}

struct OutgoingReq {
    handshake: Option<ViewerHandshake>,
    established: Option<Established>,
    /// Nom annoncé par l'hôte.
    peer_name: String,
}

struct IncomingReq {
    request_id: u64,
    from_id: String,
    /// Nom annoncé par le demandeur.
    from_name: String,
    handshake: Option<HostHandshake>,
    established: Option<Established>,
    /// Acceptée ici, par l'utilisateur ou par le mot de passe. Sans cela,
    /// l'annonce d'une session par le serveur est refusée.
    accepted: bool,
}

impl Conn {
    fn no_session(&self) {
        self.shared.emit(Event::Notice {
            message: "Aucune session en cours.".into(),
        });
    }

    fn push(&mut self, msg: &ClientMsg) {
        self.outbox.push(text(msg));
    }

    /// Négociation des clés ; `to` : le demandeur, pour un hôte.
    fn push_handshake(&mut self, hs: Handshake, to: Option<String>) {
        self.push(&ClientMsg::Peer {
            msg: PeerEnvelope::Handshake(hs).to_value(),
            to,
        });
    }

    /// Hôte : destinataire de la négociation avec le demandeur.
    fn handshake_to(&self) -> Option<String> {
        self.incoming
            .as_ref()
            .filter(|_| self.routed)
            .map(|i| i.from_id.clone())
    }

    /// Envoie un message chiffré au pair `id`.
    fn send_peer_to(&mut self, id: &str, msg: &PeerMsg) {
        let Some(s) = &mut self.session else { return };
        let to = s.addressed.then_some(id);
        if let Some(peer) = s.peers.get_mut(id) {
            self.outbox.push(sealed_text(peer, to, msg));
        }
    }

    /// Envoie un message chiffré à tous les pairs (sauf `except`).
    fn broadcast(&mut self, msg: &PeerMsg, except: Option<&str>) {
        let Some(s) = &mut self.session else { return };
        let addressed = s.addressed;
        for (id, peer) in &mut s.peers {
            if except != Some(id.as_str()) {
                self.outbox
                    .push(sealed_text(peer, addressed.then_some(id.as_str()), msg));
            }
        }
    }

    /// Message de la session locale (capture, presse-papier, transferts) :
    /// au pair, ou à tous les contrôleurs. Sans session, il est abandonné.
    fn send_peer(&mut self, msg: &PeerMsg) {
        let Some(s) = &mut self.session else { return };
        if s.role == Role::Host {
            match msg {
                PeerMsg::ScreenInfo { .. } => s.replay.screen = Some(msg.clone()),
                PeerMsg::Cursor { .. } => s.replay.cursor = Some(msg.clone()),
                PeerMsg::CursorShape { .. } if s.replay.shapes.len() < MAX_REPLAYED_SHAPES => {
                    s.replay.shapes.push(msg.clone())
                }
                // Refus d'un fichier reçu : à son expéditeur seul, avec son numéro.
                PeerMsg::FileReject { id } => {
                    if let Some((peer, remote)) = s.files.incoming.get(id).cloned() {
                        self.send_peer_to(&peer, &PeerMsg::FileReject { id: remote });
                    }
                    return;
                }
                PeerMsg::FileCancel { id } => {
                    s.files.outgoing.remove(id);
                }
                _ => {}
            }
        }
        self.broadcast(msg, None);
    }

    /// Message binaire (image, fichier) au pair, ou aux contrôleurs, chiffré
    /// pour chacun. Un contrôleur qui n'a pas annoncé ses formats ne reçoit
    /// pas d'image ; celui qui a refusé un fichier n'en reçoit pas la suite.
    fn send_binary(&mut self, data: &[u8]) {
        let Some(s) = &mut self.session else { return };
        let host = s.role == Role::Host;
        let frame = data.first().is_some_and(|&k| synkeus_proto::is_droppable(k));
        let file = if host { file_id(data) } else { None };
        if let Some((BIN_FILE_OFFER, id)) = file {
            s.files.outgoing.entry(id).or_default();
        }
        let skipped = file.and_then(|(_, id)| s.files.outgoing.get(&id));
        for (id, peer) in &mut s.peers {
            if (host && frame && peer.video.is_none()) || skipped.is_some_and(|k| k.contains(id)) {
                continue;
            }
            self.outbox
                .push(sealed_binary(peer, s.addressed.then_some(id.as_str()), data));
        }
        if let Some((BIN_FILE_END, id)) = file {
            s.files.outgoing.remove(&id);
        }
    }

    /// Hôte : envoie à chaque contrôleur la liste des contrôleurs (couleurs,
    /// pointeurs).
    fn send_controllers(&mut self) {
        let Some(s) = &mut self.session else { return };
        if s.role != Role::Host {
            return;
        }
        s.pointers_moved = false;
        let mut list: Vec<(usize, Controller)> = s
            .peers
            .iter()
            .map(|(id, p)| {
                (
                    p.slot,
                    Controller {
                        id: id.clone(),
                        name: p.label(id),
                        color: synkeus_proto::controller_color(p.slot),
                        pointer: p.pointer,
                    },
                )
            })
            .collect();
        list.sort_by_key(|(slot, _)| *slot);
        let list: Vec<Controller> = list.into_iter().map(|(_, c)| c).collect();
        let ids: Vec<String> = s.peers.keys().cloned().collect();
        for id in ids {
            let msg = PeerMsg::Controllers {
                you: id.clone(),
                list: list.clone(),
            };
            self.send_peer_to(&id, &msg);
        }
    }

    /// Hôte : les pointeurs ont bougé ; envoyés aux contrôleurs s'ils sont
    /// plusieurs (appelé à intervalle régulier).
    fn flush_pointers(&mut self) {
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.pointers_moved && s.peers.len() > 1)
        {
            self.send_controllers();
        }
    }

    /// Hôte : la liste des contrôleurs a changé.
    fn controllers_changed(&mut self) {
        let Some(s) = &self.session else { return };
        if s.role != Role::Host {
            return;
        }
        let mut list: Vec<(usize, ControllerView)> = s
            .peers
            .iter()
            .map(|(id, p)| {
                (
                    p.slot,
                    ControllerView {
                        id: id.clone(),
                        name: p.name.clone(),
                        color: synkeus_proto::controller_color(p.slot),
                        sas: p.sas.clone(),
                        pointer: p.pointer,
                    },
                )
            })
            .collect();
        list.sort_by_key(|(slot, _)| *slot);
        let list: Vec<ControllerView> = list.into_iter().map(|(_, c)| c).collect();
        // Formats vidéo : H.264 si tous ceux qui les ont annoncés le décodent.
        let announced: Vec<(bool, bool)> = s.peers.values().filter_map(|p| p.video).collect();
        if let Some(h) = &s.host {
            h.set_h264(!announced.is_empty() && announced.iter().all(|(h264, _)| *h264));
            h.set_cursor(announced.iter().any(|(_, cursor)| *cursor));
        }
        if let Some(info) = &mut lock(&self.shared.snapshot).session {
            info.controllers = list.clone();
        }
        self.shared.emit(Event::Controllers {
            you: String::new(),
            list,
        });
        self.send_controllers();
    }

    /// Ordre de l'interface.
    fn command(&mut self, cmd: ConnCmd) {
        match cmd {
            ConnCmd::Msg(m) => {
                match &m {
                    ClientMsg::CancelRequest => self.outgoing = None,
                    ClientMsg::ConnectResponse { accepted: false, .. } => self.incoming = None,
                    ClientMsg::ConnectResponse {
                        request_id,
                        accepted: true,
                        ..
                    } => {
                        if let Some(inc) = &mut self.incoming
                            && inc.request_id == *request_id
                            && inc.established.is_some()
                        {
                            inc.accepted = true;
                        }
                    }
                    _ => {}
                }
                self.push(&m);
            }
            ConnCmd::Request { target, password } => {
                let my_id = lock(&self.shared.snapshot).my_id.clone().unwrap_or_default();
                let (handshake, mut start) = ViewerHandshake::start(&my_id, &target, password);
                if let Handshake::Start { name, .. } = &mut start {
                    *name = lock(&self.shared.config).device_name();
                }
                self.outgoing = Some(OutgoingReq {
                    handshake: Some(handshake),
                    established: None,
                    peer_name: String::new(),
                });
                self.push(&ClientMsg::ConnectRequest { target_id: target });
                self.push_handshake(start, None);
            }
            ConnCmd::Peer(msg) => self.send_peer(&msg),
            ConnCmd::Chat(t) => {
                if self.session.is_none() {
                    return self.no_session();
                }
                self.shared.emit(Event::ChatMessage {
                    from_me: true,
                    text: t.clone(),
                    from: String::new(),
                });
                self.send_peer(&PeerMsg::Chat {
                    text: t,
                    from: String::new(),
                });
            }
            ConnCmd::SendFile(path) => match &mut self.session {
                Some(s) => s.transfers.send(path, self.file_tx.clone()),
                None => self.no_session(),
            },
            ConnCmd::CancelTransfer { id, incoming } => {
                if let Some(s) = &mut self.session {
                    s.transfers.cancel(id, incoming, &self.peer_tx);
                }
            }
            ConnCmd::Keyframe => {
                let request = self.session.as_mut().is_some_and(|s| {
                    s.video.need_key = true;
                    s.video.should_request()
                });
                if request {
                    self.send_peer(&PeerMsg::KeyframeRequest);
                }
            }
        }
    }

    /// Abandon de la demande sortante, avec un message pour l'utilisateur.
    fn outgoing_failed(&mut self, message: String) {
        self.outgoing = None;
        lock(&self.shared.snapshot).outgoing = None;
        self.push(&ClientMsg::CancelRequest);
        self.shared.emit(Event::ConnectRefused { message });
    }

    /// Refuse la demande entrante en cours.
    fn refuse_incoming(&mut self, reason: RefuseReason) {
        if let Some(inc) = self.incoming.take() {
            self.push(&refuse(inc.request_id, reason));
        }
    }

    /// Étape de la négociation des clés reçue de `from` (s'il est connu).
    async fn handshake(&mut self, hs: Handshake, from: Option<&str>) {
        // Hôte : seul le demandeur en cours négocie.
        let from_requester = |inc: &IncomingReq| from.is_none_or(|f| f == inc.from_id);
        match hs {
            // Hôte : début de la négociation.
            Handshake::Start { commit, password, name } => {
                let Some(inc) = &mut self.incoming else { return };
                if inc.handshake.is_some() || inc.established.is_some() || !from_requester(inc) {
                    return;
                }
                let cfg = lock(&self.shared.config).clone();
                let hash = (cfg.unattended && !cfg.unattended_password_hash.is_empty())
                    .then_some(cfg.unattended_password_hash.as_str());
                if password && hash.is_some() && lock(&self.shared.lockout).is_locked() {
                    return self.refuse_incoming(RefuseReason::TooManyAttempts);
                }
                inc.from_name = synkeus_proto::clean_name(&name);
                let my_id = lock(&self.shared.snapshot).my_id.clone().unwrap_or_default();
                match HostHandshake::reply(&inc.from_id, &my_id, &commit, password, hash) {
                    Ok((handshake, mut reply)) => {
                        if let Some(inc) = &mut self.incoming {
                            inc.handshake = Some(handshake);
                        }
                        if let Handshake::Reply { name, .. } = &mut reply {
                            *name = cfg.device_name();
                        }
                        let to = self.handshake_to();
                        self.push_handshake(reply, to);
                    }
                    Err(e) => {
                        tracing::warn!("négociation : {e:#}");
                        self.refuse_incoming(RefuseReason::HandshakeFailed);
                    }
                }
            }
            // Contrôleur : réponse de l'hôte (calcul Argon2 si mot de passe).
            Handshake::Reply { public, password, name } => {
                let Some(out) = self.outgoing.as_mut() else { return };
                let Some(handshake) = out.handshake.take() else {
                    return;
                };
                out.peer_name = synkeus_proto::clean_name(&name);
                if handshake.wants_password() && password.is_none() {
                    return self.outgoing_failed(PASSWORD_NOT_OFFERED.into());
                }
                let result = tokio::task::spawn_blocking(move || handshake.finish(&public, password.as_ref()))
                    .await
                    .map_err(anyhow::Error::from)
                    .and_then(|r| r);
                match result {
                    Ok((established, reveal)) => {
                        self.push_handshake(reveal, None);
                        let sas = established.sas.clone();
                        lock(&self.shared.snapshot).outgoing_sas = Some(sas.clone());
                        self.shared.emit(Event::RequestSecured { sas });
                        if let Some(o) = &mut self.outgoing {
                            o.established = Some(established);
                        }
                    }
                    Err(e) => {
                        tracing::warn!("négociation : {e:#}");
                        self.outgoing_failed("Le chiffrement de bout en bout n'a pas pu être établi.".into());
                    }
                }
            }
            // Hôte : fin de la négociation, puis décision.
            Handshake::Reveal { public, pake, confirm } => {
                let Some(inc) = &mut self.incoming else { return };
                if !from_requester(inc) {
                    return;
                }
                let Some(handshake) = inc.handshake.take() else { return };
                let with_password = handshake.has_password();
                match handshake.finish(&public, pake.as_deref(), &confirm) {
                    Ok(established) if established.password => {
                        lock(&self.shared.lockout).reset();
                        let (request_id, from_id) = (inc.request_id, inc.from_id.clone());
                        let from_name = inc.from_name.clone();
                        inc.established = Some(established);
                        inc.accepted = true;
                        self.shared.emit(Event::UnattendedAccepted { from_id, from_name });
                        self.push(&ClientMsg::ConnectResponse {
                            request_id,
                            accepted: true,
                            reason: None,
                        });
                    }
                    Ok(established) => {
                        let info = IncomingInfo {
                            request_id: inc.request_id,
                            from_id: inc.from_id.clone(),
                            from_name: inc.from_name.clone(),
                            sas: established.sas.clone(),
                        };
                        inc.established = Some(established);
                        lock(&self.shared.snapshot).incoming = Some(info.clone());
                        self.shared.emit(Event::IncomingRequest {
                            request_id: info.request_id,
                            from_id: info.from_id,
                            from_name: info.from_name,
                            sas: info.sas,
                        });
                    }
                    Err(e) if with_password => {
                        tracing::info!("accès sans surveillance refusé : {e:#}");
                        lock(&self.shared.lockout).record_failure();
                        self.shared.emit(Event::Notice {
                            message: format!(
                                "Mot de passe incorrect pour l'accès sans surveillance (demande de {}).",
                                format_id(&inc.from_id)
                            ),
                        });
                        self.refuse_incoming(RefuseReason::WrongPassword);
                    }
                    Err(e) => {
                        tracing::warn!("négociation : {e:#}");
                        self.refuse_incoming(RefuseReason::HandshakeFailed);
                    }
                }
            }
        }
    }

    /// Message illisible ou altéré reçu de `from` : sa session est interrompue
    /// (celle des autres contrôleurs continue).
    fn crypto_failure(&mut self, from: &str) {
        const MESSAGE: &str = "Message altéré ou illisible reçu : session interrompue par sécurité.";
        let Some(s) = &self.session else { return };
        if s.addressed && s.peers.len() > 1 {
            self.push(&ClientMsg::EndSession {
                peer: Some(from.to_string()),
            });
            self.remove_peer(from);
            self.shared.emit(Event::Notice {
                message: format!("{} : {MESSAGE}", format_id(from)),
            });
            return;
        }
        self.session = None;
        lock(&self.shared.snapshot).session = None;
        self.push(&ClientMsg::EndSession { peer: None });
        self.shared.emit(Event::SessionEnded {
            message: MESSAGE.into(),
        });
    }

    fn start_session(&mut self, role: Role, peer_id: String, peer: Peer) {
        let cfg = lock(&self.shared.config).clone();
        let host = (role == Role::Host)
            .then(|| HostSession::start(self.frame_tx.clone(), self.peer_tx.clone(), cfg.video.clone()));
        let clipboard = ClipboardSync::start(self.shared.share_clipboard.clone(), self.peer_tx.clone());
        let clipboard_tx = clipboard.sender();
        self.session = Some(Session {
            role,
            peers: BTreeMap::from([(peer_id, peer)]),
            addressed: role == Role::Host && self.routed,
            host,
            _clipboard: clipboard,
            clipboard_tx,
            transfers: Transfers::new(self.shared.clone(), download_dir(&cfg)),
            video: VideoReceiver::default(),
            replay: Replay::default(),
            files: FileRoutes::default(),
            pointers_moved: false,
        });
        if role == Role::Viewer {
            let codecs = lock(&self.shared.video_codecs).clone();
            self.send_peer(&PeerMsg::VideoSupport { codecs, cursor: true });
        } else {
            self.controllers_changed();
        }
    }

    /// Hôte : un contrôleur de plus dans la session en cours.
    fn add_peer(&mut self, peer_id: String, mut peer: Peer) {
        let Some(s) = &mut self.session else { return };
        let used: HashSet<usize> = s.peers.values().map(|p| p.slot).collect();
        peer.slot = (0..MAX_VIEWERS).find(|n| !used.contains(n)).unwrap_or(s.peers.len());
        // Les fichiers déjà en cours d'envoi ne lui parviennent pas.
        for skipped in s.files.outgoing.values_mut() {
            skipped.insert(peer_id.clone());
        }
        let replay: Vec<PeerMsg> = s
            .replay
            .screen
            .iter()
            .chain(&s.replay.shapes)
            .chain(&s.replay.cursor)
            .cloned()
            .collect();
        let who = peer.label(&peer_id);
        s.peers.insert(peer_id.clone(), peer);
        for msg in &replay {
            self.send_peer_to(&peer_id, msg);
        }
        self.shared.emit(Event::Notice {
            message: format!("{who} prend aussi la main sur cet appareil."),
        });
        self.controllers_changed();
    }

    /// Hôte : un contrôleur quitte la session, qui continue avec les autres.
    fn remove_peer(&mut self, peer_id: &str) {
        let Some(s) = &mut self.session else { return };
        let Some(peer) = s.peers.remove(peer_id) else { return };
        if let Some(h) = &s.host {
            h.leave(peer.slot);
        }
        for local in s.files.forget(peer_id) {
            s.transfers.peer_cancelled(local);
        }
        // Fichiers envoyés que plus personne ne reçoit.
        let refused: Vec<u64> = s
            .files
            .outgoing
            .iter()
            .filter(|(_, skipped)| s.peers.keys().all(|p| skipped.contains(p)))
            .map(|(id, _)| *id)
            .collect();
        for id in refused {
            s.files.outgoing.remove(&id);
            s.transfers.peer_rejected(id);
        }
        self.controllers_changed();
    }

    async fn binary(&mut self, data: Bytes) {
        let Some(session) = &mut self.session else { return };
        let (from, data) = if session.addressed {
            match synkeus_proto::unroute(&data) {
                Some((id, start)) => (id.to_string(), data.slice(start..)),
                None => return,
            }
        } else {
            match session.peers.keys().next() {
                Some(id) => (id.clone(), data),
                None => return,
            }
        };
        let Some(peer) = session.peers.get_mut(&from) else {
            return;
        };
        let Some(data) = peer.cipher.open_binary(&data) else {
            return self.crypto_failure(&from);
        };
        let data = Bytes::from(data);
        let viewer = session.role == Role::Viewer;
        match data.first() {
            // L'interface reçoit le message entier : `[type][…]`.
            Some(&BIN_FRAME_JPEG) if viewer => (self.shared.on_frame)(data),
            Some(&BIN_FRAME_H264) if viewer => {
                let Some(&[flags, a, b, c, d]) = data.get(1..6).map(|h| <&[u8; 5]>::try_from(h).unwrap()) else {
                    return;
                };
                let key = flags & H264_KEYFRAME != 0;
                if session.video.accept(key, u32::from_be_bytes([a, b, c, d])) {
                    (self.shared.on_frame)(data);
                } else if session.video.should_request() {
                    self.send_peer(&PeerMsg::KeyframeRequest);
                }
            }
            Some(&(BIN_FRAME_JPEG | BIN_FRAME_H264)) => {}
            _ => {
                let Some(msg) = FileMsg::decode(&data) else { return };
                if viewer {
                    return session.transfers.receive(msg, &self.peer_tx).await;
                }
                // Hôte : renuméroté, pour distinguer les envois des contrôleurs.
                let files = &mut session.files;
                let msg = match msg {
                    FileMsg::Offer { id, offer } => FileMsg::Offer {
                        id: files.local(&from, id),
                        offer,
                    },
                    FileMsg::Chunk { id, data } => match files.find(&from, id) {
                        Some(id) => FileMsg::Chunk { id, data },
                        None => return,
                    },
                    FileMsg::End { id, sha256 } => match files.find(&from, id) {
                        Some(id) => FileMsg::End { id, sha256 },
                        None => return,
                    },
                };
                session.transfers.receive(msg, &self.peer_tx).await;
            }
        }
    }

    fn peer_msg(&mut self, from: &str, msg: PeerMsg) {
        let Some(session) = &mut self.session else { return };
        let viewer = session.role == Role::Viewer;
        let several = session.peers.len() > 1;
        let Some(peer) = session.peers.get_mut(from) else {
            return;
        };
        match msg {
            PeerMsg::Chat { text, from: author } => {
                let text: String = text.chars().take(MAX_CHAT_LEN).collect();
                if viewer {
                    let from: String = synkeus_proto::clean_name(&author);
                    return self.shared.emit(Event::ChatMessage {
                        from_me: false,
                        text,
                        from,
                    });
                }
                // Hôte : montré, et transmis aux autres contrôleurs avec son auteur.
                let author = peer.label(from);
                self.shared.emit(Event::ChatMessage {
                    from_me: false,
                    text: text.clone(),
                    from: if several { author.clone() } else { String::new() },
                });
                if several {
                    self.broadcast(&PeerMsg::Chat { text, from: author }, Some(from));
                }
            }
            PeerMsg::Clipboard { text } => {
                if self.shared.share_clipboard.load(Ordering::Relaxed) && text.len() <= MAX_CLIPBOARD_LEN {
                    let chars = text.chars().count();
                    let _ = session.clipboard_tx.send(text.clone());
                    self.shared.emit(Event::ClipboardReceived { chars });
                    if !viewer && several {
                        self.broadcast(&PeerMsg::Clipboard { text }, Some(from));
                    }
                }
            }
            PeerMsg::FileCancel { id } => {
                let id = if viewer { Some(id) } else { session.files.find(from, id) };
                if let Some(id) = id {
                    session.transfers.peer_cancelled(id);
                }
            }
            PeerMsg::FileReject { id } => {
                // Hôte : abandonné seulement quand plus aucun contrôleur ne le reçoit.
                if let Some(skipped) = session.files.outgoing.get_mut(&id).filter(|_| !viewer) {
                    skipped.insert(from.to_string());
                    if !session.peers.keys().all(|p| skipped.contains(p)) {
                        return;
                    }
                    session.files.outgoing.remove(&id);
                }
                session.transfers.peer_rejected(id);
            }
            PeerMsg::ScreenInfo { width, height } if viewer => self.shared.emit(Event::ScreenInfo { width, height }),
            PeerMsg::HostError { message } if viewer => self.shared.emit(Event::HostError { message }),
            PeerMsg::VideoSupport { codecs, cursor } if !viewer => {
                peer.video = Some((codecs.iter().any(|c| c == "h264"), cursor));
                if let Some(h) = &session.host {
                    h.request_keyframe();
                }
                self.controllers_changed();
            }
            PeerMsg::Cursor { x, y, visible, shape } if viewer => {
                self.shared.emit(Event::Cursor { x, y, visible, shape })
            }
            PeerMsg::CursorShape {
                id,
                width,
                height,
                hot_x,
                hot_y,
                rgba,
            } if viewer => self.shared.emit(Event::CursorShape {
                id,
                width,
                height,
                hot_x,
                hot_y,
                rgba,
            }),
            PeerMsg::Controllers { you, list } if viewer => {
                let list = list
                    .into_iter()
                    .take(MAX_VIEWERS)
                    .map(|c| ControllerView {
                        name: synkeus_proto::clean_name(&c.name),
                        id: c.id,
                        color: c.color.chars().take(7).collect(),
                        sas: String::new(),
                        pointer: c.pointer,
                    })
                    .collect();
                self.shared.emit(Event::Controllers { you, list });
            }
            PeerMsg::KeyframeRequest => {
                if let Some(h) = &session.host {
                    h.request_keyframe();
                }
            }
            input @ (PeerMsg::MouseMove { .. }
            | PeerMsg::MouseButton { .. }
            | PeerMsg::Wheel { .. }
            | PeerMsg::Key { .. }) => {
                let Some(h) = &session.host else { return };
                let color = synkeus_proto::controller_color(peer.slot);
                let name = peer.label(from);
                if !peer.named {
                    h.name(peer.slot, name.clone());
                    peer.named = true;
                }
                match input {
                    PeerMsg::MouseMove { x, y } => {
                        peer.pointer = Some((x, y));
                        session.pointers_moved = true;
                        self.shared.emit(Event::ControllerPointer {
                            peer_id: from.to_string(),
                            name,
                            color,
                            x,
                            y,
                            click: false,
                        });
                    }
                    PeerMsg::MouseButton { down: true, .. } => {
                        let (x, y) = peer.pointer.unwrap_or((0.5, 0.5));
                        self.shared.emit(Event::ControllerPointer {
                            peer_id: from.to_string(),
                            name,
                            color,
                            x,
                            y,
                            click: true,
                        });
                    }
                    _ => {}
                }
                h.input(peer.slot, input);
            }
            _ => {}
        }
    }

    /// Traite un message du serveur.
    async fn server_msg(&mut self, msg: ServerMsg, registered: &mut bool) -> Result<(), Stop> {
        let shared = self.shared.clone();
        match msg {
            ServerMsg::Welcome {
                id,
                features,
                password_salt,
                ..
            } => {
                *registered = true;
                self.routed = features.iter().any(|f| f == FEATURE_MULTI_VIEWER);
                lock(&shared.snapshot).my_id = Some(id.clone());
                shared.status(ServerStatus::Connected, None, false);
                shared.emit(Event::Registered { id });
                if let Some(password) = self.clear_password.take() {
                    tokio::spawn(async move { shared.save_server_key(password, password_salt).await });
                }
            }
            ServerMsg::Error { code, message } => {
                let text = error_message(code, &message);
                if code.is_fatal() {
                    return Err(Stop::Fatal(text));
                }
                self.outgoing = None;
                lock(&shared.snapshot).outgoing = None;
                shared.emit(Event::Notice { message: text });
            }
            // La demande n'est présentée qu'une fois le chiffrement négocié.
            ServerMsg::IncomingRequest { request_id, from_id } => {
                self.incoming = Some(IncomingReq {
                    request_id,
                    from_id,
                    from_name: String::new(),
                    handshake: None,
                    established: None,
                    accepted: false,
                });
            }
            ServerMsg::RequestCancelled { request_id } => {
                self.incoming = None;
                lock(&shared.snapshot).incoming = None;
                shared.emit(Event::IncomingCancelled { request_id });
            }
            ServerMsg::ConnectRefused { reason } => {
                self.outgoing = None;
                lock(&shared.snapshot).outgoing = None;
                shared.emit(Event::ConnectRefused {
                    message: refuse_message(reason).into(),
                });
            }
            ServerMsg::SessionStarted { role, peer_id } => {
                let (established, peer_name) = match role {
                    Role::Viewer => self
                        .outgoing
                        .take()
                        .map_or((None, String::new()), |o| (o.established, o.peer_name)),
                    // Le serveur n'ouvre pas de session à la place de
                    // l'utilisateur : il faut une demande acceptée ici.
                    Role::Host => match self.incoming.take_if(|i| i.from_id == peer_id) {
                        Some(i) if i.accepted => (i.established, i.from_name),
                        Some(i) => {
                            shared.emit(Event::IncomingCancelled {
                                request_id: i.request_id,
                            });
                            (None, String::new())
                        }
                        None => (None, String::new()),
                    },
                };
                {
                    let mut s = lock(&shared.snapshot);
                    s.outgoing = None;
                    if s.incoming.as_ref().is_some_and(|i| i.from_id == peer_id) {
                        s.incoming = None;
                    }
                }
                let Some(established) = established else {
                    self.push(&ClientMsg::EndSession {
                        peer: self.routed.then(|| peer_id.clone()),
                    });
                    shared.emit(Event::Notice {
                        message: "Session refusée : elle n'a pas été acceptée ou n'est pas chiffrée de bout en bout."
                            .into(),
                    });
                    return Ok(());
                };
                let sas = established.sas.clone();
                let peer = Peer {
                    cipher: established.cipher,
                    name: peer_name.clone(),
                    sas: sas.clone(),
                    slot: 0,
                    video: None,
                    pointer: None,
                    named: false,
                };
                // Hôte déjà en session : un contrôleur de plus.
                if role == Role::Host && self.session.as_ref().is_some_and(|s| s.role == Role::Host) {
                    self.add_peer(peer_id, peer);
                    return Ok(());
                }
                lock(&shared.snapshot).session = Some(SessionInfo {
                    role: Some(role),
                    peer_id: peer_id.clone(),
                    peer_name: peer_name.clone(),
                    sas: sas.clone(),
                    controllers: Vec::new(),
                });
                if role == Role::Viewer {
                    let recorded = shared.change_book(|b| {
                        b.record(&peer_id, &peer_name, unix_now());
                        Ok(())
                    });
                    if let Err(e) = recorded {
                        tracing::warn!("carnet d'adresses : {e:#}");
                    }
                }
                shared.emit(Event::SessionStarted {
                    role,
                    peer_id: peer_id.clone(),
                    peer_name,
                    sas,
                });
                self.start_session(role, peer_id, peer);
            }
            ServerMsg::SessionEnded { reason, peer_id } => {
                // Hôte : un contrôleur part, les autres restent.
                if let (Some(id), Some(s)) = (&peer_id, &self.session)
                    && s.role == Role::Host
                {
                    // Déjà retiré (message altéré) : rien de plus.
                    let Some(who) = s.peers.get(id).map(|p| p.label(id)) else {
                        return Ok(());
                    };
                    if s.peers.len() > 1 {
                        self.remove_peer(id);
                        let message = match reason {
                            EndReason::Ended => format!("{who} a été déconnecté."),
                            EndReason::PeerEnded => format!("{who} a quitté la session."),
                            EndReason::PeerDisconnected => format!("{who} s'est déconnecté."),
                        };
                        shared.emit(Event::Notice { message });
                        return Ok(());
                    }
                }
                lock(&shared.snapshot).session = None;
                if self.session.take().is_none() {
                    return Ok(());
                }
                let message = match reason {
                    EndReason::Ended => "Session terminée.",
                    EndReason::PeerEnded => "L'autre utilisateur a mis fin à la session.",
                    EndReason::PeerDisconnected => "L'autre appareil s'est déconnecté.",
                };
                shared.emit(Event::SessionEnded {
                    message: message.into(),
                });
            }
            ServerMsg::Peer { msg, from } => match PeerEnvelope::from_value(msg) {
                Some(PeerEnvelope::Handshake(hs)) => self.handshake(hs, from.as_deref()).await,
                Some(PeerEnvelope::Sealed(sealed)) => {
                    let Some(session) = &mut self.session else {
                        return Ok(());
                    };
                    // Sans expéditeur (serveur d'une version précédente) : le seul pair.
                    let Some(from) = from.or_else(|| session.peers.keys().next().cloned()) else {
                        return Ok(());
                    };
                    let Some(peer) = session.peers.get_mut(&from) else {
                        return Ok(());
                    };
                    let Some(json) = peer.cipher.open_text(&sealed) else {
                        self.crypto_failure(&from);
                        return Ok(());
                    };
                    if let Some(msg) = serde_json::from_slice(&json).ok().and_then(PeerMsg::from_value) {
                        self.peer_msg(&from, msg);
                    }
                }
                None => {}
            },
        }
        Ok(())
    }
}

fn refuse(request_id: u64, reason: RefuseReason) -> ClientMsg {
    ClientMsg::ConnectResponse {
        request_id,
        accepted: false,
        reason: Some(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Connexion sans réseau : les messages du serveur sont donnés à la main.
    fn conn(core: &Core) -> Conn {
        Conn {
            clear_password: None,
            shared: core.shared.clone(),
            frame_tx: mpsc::channel(1).0,
            peer_tx: mpsc::unbounded_channel().0,
            file_tx: mpsc::channel(1).0,
            session: None,
            outgoing: None,
            incoming: None,
            outbox: Vec::new(),
            routed: true,
        }
    }

    /// Un serveur malveillant négocie les clés puis annonce la session sans
    /// que l'hôte ait accepté : elle ne doit pas démarrer.
    #[test]
    fn server_cannot_open_session_without_consent() {
        let dir = std::env::temp_dir().join(format!("synkeus-consent-{}", std::process::id()));
        let core = Core::start(dir.clone(), |_| {}, |_| {}).unwrap();
        let mut conn = conn(&core);
        // Créé à part : `Core` a sa propre exécution, à ne pas abandonner dans celle-ci.
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut registered = true;
        let peer = |hs| ServerMsg::Peer {
            msg: PeerEnvelope::Handshake(hs).to_value(),
            from: Some("111".into()),
        };
        let request = ServerMsg::IncomingRequest {
            request_id: 1,
            from_id: "111".into(),
        };
        assert!(rt.block_on(conn.server_msg(request, &mut registered)).is_ok());
        let my_id = lock(&core.shared.snapshot).my_id.clone().unwrap_or_default();
        let (viewer, start) = ViewerHandshake::start("111", &my_id, None);
        assert!(rt.block_on(conn.server_msg(peer(start), &mut registered)).is_ok());
        let reply = serde_json::from_slice::<ClientMsg>(&conn.outbox.pop().unwrap().into_data()).unwrap();
        let ClientMsg::Peer { msg, .. } = reply else {
            panic!("Reply attendu")
        };
        let Some(PeerEnvelope::Handshake(Handshake::Reply { public, password, .. })) = PeerEnvelope::from_value(msg)
        else {
            panic!("Reply attendu")
        };
        let (_, reveal) = viewer.finish(&public, password.as_ref()).unwrap();
        assert!(rt.block_on(conn.server_msg(peer(reveal), &mut registered)).is_ok());

        let started = ServerMsg::SessionStarted {
            role: Role::Host,
            peer_id: "111".into(),
        };
        assert!(rt.block_on(conn.server_msg(started, &mut registered)).is_ok());
        assert!(conn.session.is_none(), "session ouverte sans accord");
        assert!(lock(&core.shared.snapshot).incoming.is_none());
        let sent = serde_json::from_slice::<ClientMsg>(&conn.outbox.pop().unwrap().into_data()).unwrap();
        assert_eq!(
            sent,
            ClientMsg::EndSession {
                peer: Some("111".into())
            }
        );
        drop(core);
        std::fs::remove_dir_all(dir).ok();
    }
}
