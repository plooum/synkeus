//! Protocole Synkeus.
//!
//! Toutes les connexions passent par un WebSocket chiffré (TLS) entre chaque
//! client et le serveur relais. Deux types de messages circulent :
//!
//! * des messages **texte** JSON : [`ClientMsg`] (client → serveur) et
//!   [`ServerMsg`] (serveur → client) ;
//! * des messages **binaires**, relayés tels quels vers le pair de la session.
//!   Leur premier octet indique leur nature : image de l'écran
//!   ([`BIN_FRAME_JPEG`], abandonnable si le réseau sature) ou morceau de
//!   fichier ([`BIN_FILE_OFFER`], [`BIN_FILE_CHUNK`], [`BIN_FILE_END`], jamais
//!   abandonnés, et relayés dans l'ordre).
//!
//! Les messages échangés entre les deux pairs ([`PeerEnvelope`]) sont
//! transportés dans `ClientMsg::Peer` / `ServerMsg::Peer` sous forme de JSON
//! opaque : le serveur les relaie sans les interpréter.
//!
//! # Plusieurs contrôleurs
//!
//! Un hôte qui l'annonce ([`FEATURE_MULTI_VIEWER`], sur un serveur qui
//! l'annonce aussi) peut être contrôlé par plusieurs personnes à la fois,
//! chacune avec ses propres clés. Le serveur aiguille alors les messages :
//! `ServerMsg::Peer` indique l'expéditeur, `ClientMsg::Peer` de l'hôte son
//! destinataire, et les messages binaires échangés avec l'hôte sont adressés
//! ([`BIN_ROUTED`]). Les contrôleurs, eux, ne voient aucune différence.
//!
//! # Chiffrement de bout en bout
//!
//! Pendant la demande de prise en main, les deux pairs négocient des clés
//! ([`Handshake`]) : échange X25519 avec engagement préalable du contrôleur,
//! complété par SPAKE2 quand l'accès sans surveillance est demandé, pour que
//! le mot de passe authentifie l'échange sans jamais circuler. Ensuite, tous
//! les messages entre pairs ([`PeerMsg`] scellés, images, fichiers) sont
//! chiffrés avec ChaCha20-Poly1305 : le serveur ne voit que le premier octet
//! des messages binaires, qui lui sert à les acheminer.

#[cfg(feature = "password")]
pub mod password;

use serde::{Deserialize, Serialize};

/// Version du protocole. Le serveur refuse les clients d'une autre version.
pub const PROTOCOL_VERSION: u32 = 2;

/// Port par défaut du serveur relais.
pub const DEFAULT_PORT: u16 = 8443;

/// Taille maximale d'un message WebSocket (binaire ou texte).
pub const MAX_MESSAGE_SIZE: usize = 16 * 1024 * 1024;

/// Message binaire : image JPEG de l'écran de l'hôte.
pub const BIN_FRAME_JPEG: u8 = 1;
/// Message binaire : image H.264 (Annex B) de l'écran de l'hôte,
/// `[5][drapeaux : 1 = image clé][numéro : u32][données]`.
pub const BIN_FRAME_H264: u8 = 5;
/// Drapeau d'une image H.264 : image clé (décodable seule).
pub const H264_KEYFRAME: u8 = 1;
/// Message binaire : annonce d'un fichier, `[2][id: u64][JSON FileOffer]`.
pub const BIN_FILE_OFFER: u8 = 2;
/// Message binaire : morceau de fichier, `[3][id: u64][données]`.
pub const BIN_FILE_CHUNK: u8 = 3;
/// Message binaire : fin de fichier, `[4][id: u64][SHA-256 : 32 octets]`.
pub const BIN_FILE_END: u8 = 4;

/// Message binaire adressé, entre le serveur et un hôte à plusieurs
/// contrôleurs : `[0xF0][longueur : u8][numéro du contrôleur][message]`.
/// Le numéro est le destinataire (hôte → serveur) ou l'expéditeur
/// (serveur → hôte) ; le message est un message binaire ordinaire.
pub const BIN_ROUTED: u8 = 0xF0;

/// Fonctionnalité annoncée dans `Hello` et `Welcome` : plusieurs contrôleurs
/// sur un même hôte.
pub const FEATURE_MULTI_VIEWER: &str = "multi_viewer";
/// Nombre maximal de contrôleurs simultanés sur un hôte.
pub const MAX_VIEWERS: usize = 8;

/// Adresse un message binaire (voir [`BIN_ROUTED`]).
pub fn route(id: &str, msg: &[u8]) -> Vec<u8> {
    let id = &id.as_bytes()[..id.len().min(255)];
    let mut out = Vec::with_capacity(2 + id.len() + msg.len());
    out.push(BIN_ROUTED);
    out.push(id.len() as u8);
    out.extend_from_slice(id);
    out.extend_from_slice(msg);
    out
}

/// Lit un message binaire adressé : (numéro, début du message dans `data`).
pub fn unroute(data: &[u8]) -> Option<(&str, usize)> {
    let (&kind, rest) = data.split_first()?;
    let (&len, rest) = rest.split_first()?;
    if kind != BIN_ROUTED || rest.len() <= usize::from(len) {
        return None;
    }
    let id = std::str::from_utf8(&rest[..usize::from(len)]).ok()?;
    Some((id, 2 + usize::from(len)))
}

/// Couleurs des contrôleurs, dans l'ordre d'arrivée : celle de leur curseur
/// sur l'écran de l'hôte et chez les autres contrôleurs.
pub const CONTROLLER_COLORS: [(u8, u8, u8); MAX_VIEWERS] = [
    (0xff, 0x8a, 0x00), // orange
    (0x1e, 0x88, 0xe5), // bleu
    (0x43, 0xa0, 0x47), // vert
    (0xd8, 0x1b, 0x60), // framboise
    (0x8e, 0x24, 0xaa), // violet
    (0x00, 0xac, 0xc1), // turquoise
    (0xf4, 0x51, 0x1e), // rouge orangé
    (0x6d, 0x4c, 0x41), // brun
];

/// Couleur du contrôleur `slot` (0 : le premier arrivé), en `#rrggbb`.
pub fn controller_color(slot: usize) -> String {
    let (r, g, b) = CONTROLLER_COLORS[slot % CONTROLLER_COLORS.len()];
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Taille des morceaux de fichier.
pub const FILE_CHUNK_SIZE: usize = 64 * 1024;
/// Longueur maximale d'un message de chat, en caractères.
pub const MAX_CHAT_LEN: usize = 4000;
/// Taille maximale du texte du presse-papier partagé, en octets.
pub const MAX_CLIPBOARD_LEN: usize = 256 * 1024;

/// Un message binaire peut-il être abandonné quand le destinataire ne suit pas ?
/// Seules les images de l'écran le peuvent : une image plus récente suivra.
pub fn is_droppable(kind: u8) -> bool {
    kind == BIN_FRAME_JPEG || kind == BIN_FRAME_H264
}

/// Description d'un fichier envoyé.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileOffer {
    pub name: String,
    pub size: u64,
}

/// Message binaire de transfert de fichier, décodé.
#[derive(Debug, Clone, PartialEq)]
pub enum FileMsg<'a> {
    Offer { id: u64, offer: FileOffer },
    Chunk { id: u64, data: &'a [u8] },
    End { id: u64, sha256: [u8; 32] },
}

impl FileMsg<'_> {
    pub fn encode(&self) -> Vec<u8> {
        let (kind, id) = match self {
            FileMsg::Offer { id, .. } => (BIN_FILE_OFFER, id),
            FileMsg::Chunk { id, .. } => (BIN_FILE_CHUNK, id),
            FileMsg::End { id, .. } => (BIN_FILE_END, id),
        };
        let mut out = Vec::with_capacity(
            9 + if let FileMsg::Chunk { data, .. } = self {
                data.len()
            } else {
                64
            },
        );
        out.push(kind);
        out.extend_from_slice(&id.to_be_bytes());
        match self {
            FileMsg::Offer { offer, .. } => out.extend(serde_json::to_vec(offer).expect("sérialisable")),
            FileMsg::Chunk { data, .. } => out.extend_from_slice(data),
            FileMsg::End { sha256, .. } => out.extend_from_slice(sha256),
        }
        out
    }

    /// Décode un message binaire de fichier ; `None` s'il est invalide ou d'un autre type.
    pub fn decode(data: &[u8]) -> Option<FileMsg<'_>> {
        let (&kind, rest) = data.split_first()?;
        let (id, payload) = rest.split_first_chunk::<8>()?;
        let id = u64::from_be_bytes(*id);
        match kind {
            BIN_FILE_OFFER => Some(FileMsg::Offer {
                id,
                offer: serde_json::from_slice(payload).ok()?,
            }),
            BIN_FILE_CHUNK => Some(FileMsg::Chunk { id, data: payload }),
            BIN_FILE_END => Some(FileMsg::End {
                id,
                sha256: payload.try_into().ok()?,
            }),
            _ => None,
        }
    }
}

/// Messages envoyés par un client au serveur.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    /// Premier message obligatoire après l'ouverture du WebSocket.
    Hello {
        protocol: u32,
        /// Clé secrète propre à l'appareil, générée au premier lancement.
        /// Le serveur l'associe durablement à un numéro.
        device_key: String,
        /// Mot de passe du serveur, s'il en exige un, ou la clé qui en est
        /// tirée (voir `password_salt` dans [`ServerMsg::Welcome`]).
        server_password: Option<String>,
        client_version: String,
        /// Nom de l'appareil, pour le tableau de bord du serveur (absent
        /// avant la 0.4).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Fonctionnalités prises en charge (voir [`FEATURE_MULTI_VIEWER`]).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        features: Vec<String>,
    },
    /// Demande de prise en main de l'appareil `target_id`. La négociation
    /// des clés suit aussitôt, dans des messages `Peer`.
    ConnectRequest { target_id: String },
    /// Annule la demande en cours.
    CancelRequest,
    /// Réponse de l'hôte à une demande entrante.
    ConnectResponse {
        request_id: u64,
        accepted: bool,
        reason: Option<RefuseReason>,
    },
    /// Met fin à la session en cours. Hôte à plusieurs contrôleurs : `peer`
    /// ne déconnecte que ce contrôleur.
    EndSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        peer: Option<String>,
    },
    /// Message destiné au pair (voir [`PeerEnvelope`]) : pendant une demande,
    /// à l'autre appareil concerné ; pendant une session, au pair. Hôte à
    /// plusieurs contrôleurs : `to` désigne le contrôleur (ou le demandeur).
    Peer {
        msg: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
    },
}

/// Messages envoyés par le serveur à un client.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    /// Inscription réussie : numéro attribué à cet appareil.
    Welcome {
        id: String,
        server_version: String,
        /// Fonctionnalités du serveur (voir [`FEATURE_MULTI_VIEWER`]).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        features: Vec<String>,
        /// Sel (hexadécimal) avec lequel le client tire du mot de passe la
        /// clé qu'il garde à sa place. Vide : ce serveur n'exige pas de mot
        /// de passe. Absent : clé non prise en charge (avant la 0.8).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password_salt: Option<String>,
    },
    /// Erreur. Le serveur ferme la connexion après les erreurs fatales.
    Error { code: ErrorCode, message: String },
    /// Quelqu'un demande à prendre la main sur cet appareil.
    IncomingRequest { request_id: u64, from_id: String },
    /// La demande entrante a été annulée ou a expiré.
    RequestCancelled { request_id: u64 },
    /// La demande de prise en main a été refusée.
    ConnectRefused { reason: RefuseReason },
    /// La session commence. Hôte à plusieurs contrôleurs : envoyé pour
    /// chaque contrôleur accepté.
    SessionStarted { role: Role, peer_id: String },
    /// La session est terminée. Hôte à plusieurs contrôleurs : seul le
    /// contrôleur `peer_id` est parti (la session continue s'il en reste).
    SessionEnded {
        reason: EndReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        peer_id: Option<String>,
    },
    /// Message relayé depuis le pair de la session ; `from` : son numéro.
    Peer {
        msg: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RefuseReason {
    /// L'appareil demandé n'est pas connecté au serveur.
    Offline,
    /// L'un des deux appareils est déjà en session ou en attente.
    Busy,
    /// L'utilisateur de l'hôte a refusé.
    Declined,
    /// Mot de passe d'accès sans surveillance incorrect.
    WrongPassword,
    /// Personne n'a répondu à temps.
    Timeout,
    /// On ne peut pas prendre la main sur son propre appareil.
    SelfConnect,
    /// Trop de tentatives : réessayez plus tard.
    TooManyAttempts,
    /// La négociation du chiffrement de bout en bout a échoué.
    HandshakeFailed,
    /// L'appareil n'accepte que l'accès sans surveillance (service système) :
    /// il faut son mot de passe.
    PasswordRequired,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Mot de passe du serveur absent ou incorrect.
    BadServerPassword,
    /// Version du protocole incompatible.
    ProtocolMismatch,
    /// Message invalide.
    BadRequest,
    /// Plus aucun numéro libre : augmentez la longueur des numéros.
    IdSpaceFull,
    /// Trop de requêtes.
    RateLimited,
    /// Le même appareil s'est connecté ailleurs.
    Replaced,
    /// Action impossible dans l'état actuel (pas de session, etc.).
    InvalidState,
}

impl ErrorCode {
    /// Les erreurs fatales ferment la connexion et ne doivent pas être
    /// suivies d'une reconnexion automatique.
    pub fn is_fatal(self) -> bool {
        matches!(
            self,
            ErrorCode::BadServerPassword | ErrorCode::ProtocolMismatch | ErrorCode::IdSpaceFull | ErrorCode::Replaced
        )
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// L'appareil partage son écran et reçoit souris et clavier.
    Host,
    /// L'appareil voit et contrôle l'hôte.
    Viewer,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    /// Le pair a mis fin à la session.
    PeerEnded,
    /// Ce client a mis fin à la session.
    Ended,
    /// Le pair s'est déconnecté du serveur.
    PeerDisconnected,
}

/// Taille maximale d'un message entre pairs pendant une demande (négociation).
pub const MAX_HANDSHAKE_SIZE: usize = 4096;

/// Contenu de `ClientMsg::Peer` / `ServerMsg::Peer`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PeerEnvelope {
    /// Négociation des clés, en clair, pendant la demande.
    Handshake(Handshake),
    /// [`PeerMsg`] chiffré, en base64 : `[compteur : u64][chiffré + étiquette]`.
    Sealed(String),
}

impl PeerEnvelope {
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("PeerEnvelope est toujours sérialisable")
    }

    pub fn from_value(value: serde_json::Value) -> Option<Self> {
        serde_json::from_value(value).ok()
    }
}

/// Négociation des clés de bout en bout. Les octets sont codés en base64.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Handshake {
    /// Contrôleur → hôte : engagement SHA-256 sur sa clé publique X25519, et
    /// souhait d'un accès sans surveillance par mot de passe.
    ///
    /// `name` : nom que l'appareil se donne (absent avant la 0.4). Il n'est
    /// qu'indicatif : seul le code de sécurité prouve l'identité du pair.
    Start {
        commit: String,
        password: bool,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
    },
    /// Hôte → contrôleur : clé publique X25519 de l'hôte et, s'il accepte
    /// l'accès sans surveillance, le défi SPAKE2.
    Reply {
        public: String,
        password: Option<PasswordChallenge>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
    },
    /// Contrôleur → hôte : sa clé publique (qui doit correspondre à
    /// l'engagement), sa part SPAKE2, et la preuve qu'il a dérivé les clés.
    Reveal {
        public: String,
        pake: Option<String>,
        confirm: String,
    },
}

/// Longueur maximale (en caractères) du nom d'un appareil.
pub const MAX_NAME_CHARS: usize = 64;

/// Nom d'appareil affichable : sans caractères de contrôle, espaces réduits,
/// longueur limitée. Vide si rien d'utilisable.
pub fn clean_name(name: &str) -> String {
    name.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_NAME_CHARS)
        .collect()
}

/// Défi de l'accès sans surveillance : le contrôleur dérive la même clé que
/// l'hôte avec Argon2 (`params` : chaîne PHC sans empreinte), puis SPAKE2.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PasswordChallenge {
    pub params: String,
    pub pake: String,
}

/// Messages échangés de bout en bout entre les deux pairs d'une session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PeerMsg {
    /// Hôte → contrôleur : dimensions de l'écran partagé, en pixels.
    ScreenInfo {
        width: u32,
        height: u32,
        /// Système de l'hôte (« windows », « macos », « linux »), pour les
        /// raccourcis (Ctrl ou Commande). Absent avant la 0.10.0 : vide.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        os: String,
    },
    /// Hôte → contrôleur : problème côté hôte (capture impossible…).
    HostError { message: String },
    /// Contrôleur → hôte : formats vidéo que le contrôleur sait décoder
    /// (« h264 »), et s'il affiche le curseur de l'hôte. Sans ce message,
    /// l'hôte envoie du JPEG, sans curseur.
    VideoSupport {
        codecs: Vec<String>,
        /// Absent chez les contrôleurs 0.3.0 : faux.
        #[serde(default)]
        cursor: bool,
    },
    /// Hôte → contrôleur : curseur de l'hôte, position normalisée entre 0 et
    /// 1 sur l'écran partagé. `shape` désigne une forme déjà envoyée par
    /// [`PeerMsg::CursorShape`] (0 : forme inconnue, flèche par défaut).
    Cursor { x: f32, y: f32, visible: bool, shape: u32 },
    /// Hôte → contrôleur : nouvelle forme de curseur, envoyée une fois par
    /// session. `rgba` : pixels RGBA non prémultipliés, en base64.
    CursorShape {
        id: u32,
        width: u32,
        height: u32,
        hot_x: u32,
        hot_y: u32,
        rgba: String,
    },
    /// Contrôleur → hôte : image perdue ou illisible, envoyer une image clé.
    KeyframeRequest,
    /// Contrôleur → hôte : position du pointeur, normalisée entre 0 et 1.
    MouseMove { x: f32, y: f32 },
    /// Contrôleur → hôte : bouton de souris pressé ou relâché.
    MouseButton { button: MouseButton, down: bool },
    /// Contrôleur → hôte : molette, en crans (positif = vers le bas / la droite).
    Wheel { dx: i32, dy: i32 },
    /// Contrôleur → hôte : touche pressée ou relâchée.
    /// `key` et `code` reprennent `KeyboardEvent.key` et `KeyboardEvent.code`.
    Key { key: String, code: String, down: bool },
    /// Dans les deux sens : message de chat. `from` : hôte à plusieurs
    /// contrôleurs, nom de celui qui l'a écrit, quand l'hôte le fait suivre.
    Chat {
        text: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        from: String,
    },
    /// Hôte → contrôleurs : les personnes qui contrôlent l'hôte, leur couleur
    /// et leur pointeur (pour afficher celui des autres). `you` : le numéro
    /// du destinataire. Envoyé quand quelqu'un arrive, part ou bouge.
    Controllers { you: String, list: Vec<Controller> },
    /// Dans les deux sens : nouveau contenu texte du presse-papier.
    Clipboard { text: String },
    /// Expéditeur → destinataire : l'envoi du fichier `id` est abandonné.
    FileCancel { id: u64 },
    /// Destinataire → expéditeur : le fichier `id` est refusé ou annulé.
    FileReject { id: u64 },
}

/// Un contrôleur, vu par l'hôte (voir [`PeerMsg::Controllers`]).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Controller {
    pub id: String,
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    /// Dernière position de son pointeur (normalisée), s'il a bougé.
    pub pointer: Option<(f32, f32)>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

impl PeerMsg {
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("PeerMsg est toujours sérialisable")
    }

    /// Interprète un message de pair. Renvoie `None` pour un type inconnu
    /// (fonctionnalité d'une version plus récente) : il doit être ignoré.
    pub fn from_value(value: serde_json::Value) -> Option<Self> {
        serde_json::from_value(value).ok()
    }
}

/// Ne garde que les chiffres d'un numéro saisi (« 123 456-789 » → « 123456789 »).
pub fn normalize_id(input: &str) -> String {
    input.chars().filter(char::is_ascii_digit).collect()
}

/// Présente un numéro par groupes de trois chiffres : « 123 456 789 ».
pub fn format_id(id: &str) -> String {
    let digits = normalize_id(id);
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(clean_name("  PC \t de\nPaul\u{7} "), "PC de Paul");
        assert_eq!(clean_name(" \n "), "");
        assert_eq!(clean_name(&"é".repeat(100)).chars().count(), MAX_NAME_CHARS);
    }

    #[test]
    fn ids() {
        assert_eq!(normalize_id(" 123 456-789 "), "123456789");
        assert_eq!(format_id("123456789"), "123 456 789");
        assert_eq!(format_id("1234"), "1 234");
        assert_eq!(format_id("123"), "123");
    }

    #[test]
    fn json_shape() {
        let msg = ClientMsg::ConnectRequest {
            target_id: "123".into(),
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert_eq!(json, r#"{"type":"connect_request","target_id":"123"}"#);
        // Sans nom : identique à la 0.3 ; un message 0.3 se lit sans nom.
        let env = PeerEnvelope::Handshake(Handshake::Start {
            commit: "AA==".into(),
            password: true,
            name: String::new(),
        });
        let v03 = serde_json::json!({"handshake": {"step": "start", "commit": "AA==", "password": true}});
        assert_eq!(env.to_value(), v03);
        assert_eq!(PeerEnvelope::from_value(v03), Some(env));
        let named = PeerEnvelope::Handshake(Handshake::Start {
            commit: "AA==".into(),
            password: false,
            name: "PC de Paul".into(),
        });
        assert_eq!(PeerEnvelope::from_value(named.to_value()), Some(named));
        assert_eq!(
            PeerEnvelope::Sealed("xyz".into()).to_value(),
            serde_json::json!({"sealed": "xyz"})
        );
        let peer = PeerMsg::MouseButton {
            button: MouseButton::Left,
            down: true,
        };
        assert_eq!(PeerMsg::from_value(peer.to_value()), Some(peer));
        assert_eq!(PeerMsg::from_value(serde_json::json!({"type": "future_feature"})), None);
    }

    #[test]
    fn compatible_with_0_5() {
        // Les messages des versions précédentes se lisent toujours…
        let end: ClientMsg = serde_json::from_str(r#"{"type":"end_session"}"#).unwrap();
        assert_eq!(end, ClientMsg::EndSession { peer: None });
        let peer: ServerMsg = serde_json::from_str(r#"{"type":"peer","msg":{"sealed":"x"}}"#).unwrap();
        assert!(matches!(peer, ServerMsg::Peer { from: None, .. }));
        let chat = PeerMsg::from_value(serde_json::json!({"type": "chat", "text": "salut"})).unwrap();
        assert_eq!(
            chat,
            PeerMsg::Chat {
                text: "salut".into(),
                from: String::new()
            }
        );
        // … et sans les nouveaux champs, les messages sont identiques.
        assert_eq!(
            serde_json::to_string(&ClientMsg::EndSession { peer: None }).unwrap(),
            r#"{"type":"end_session"}"#
        );
        let ended = ServerMsg::SessionEnded {
            reason: EndReason::Ended,
            peer_id: None,
        };
        assert_eq!(
            serde_json::to_string(&ended).unwrap(),
            r#"{"type":"session_ended","reason":"ended"}"#
        );
    }

    #[test]
    fn routed_binary() {
        let msg = [BIN_FRAME_JPEG, 1, 2, 3];
        let routed = route("123456789", &msg);
        let (id, start) = unroute(&routed).unwrap();
        assert_eq!(id, "123456789");
        assert_eq!(&routed[start..], &msg);
        assert_eq!(unroute(&msg), None);
        assert_eq!(unroute(&[BIN_ROUTED, 3, b'1', b'2']), None, "tronqué");
        assert_eq!(unroute(&route("1", &[])), None, "sans message");
        assert_eq!(controller_color(0), "#ff8a00");
        assert_eq!(controller_color(MAX_VIEWERS), controller_color(0));
    }

    #[test]
    fn file_messages() {
        let offer = FileMsg::Offer {
            id: 7,
            offer: FileOffer {
                name: "été.txt".into(),
                size: 12,
            },
        };
        let chunk = FileMsg::Chunk {
            id: 7,
            data: b"bonjour",
        };
        let end = FileMsg::End {
            id: u64::MAX,
            sha256: [9; 32],
        };
        for msg in [offer, chunk, end] {
            let bytes = msg.encode();
            assert!(!is_droppable(bytes[0]));
            assert_eq!(FileMsg::decode(&bytes), Some(msg));
        }
        assert_eq!(FileMsg::decode(&[BIN_FILE_END, 0, 0]), None);
        assert_eq!(FileMsg::decode(&[BIN_FRAME_JPEG; 20]), None);
        assert!(is_droppable(BIN_FRAME_JPEG));
    }
}
