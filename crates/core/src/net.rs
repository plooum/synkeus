//! Connexion chiffrée au serveur : analyse de l'adresse, TLS avec
//! vérification classique (autorités reconnues) ou certificat épinglé.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

pub type Ws = WebSocketStream<TlsStream<TcpStream>>;

#[derive(Debug, Clone, PartialEq)]
pub struct ServerAddr {
    pub host: String,
    pub port: u16,
    /// URL WebSocket complète (toujours `wss://`).
    pub url: String,
    /// Clé des certificats approuvés : « hôte:port ».
    pub key: String,
}

/// Analyse l'adresse saisie : « hote », « hote:port », « [::1]:port »,
/// « wss://hote/chemin » ou « https://hote/chemin ». Les adresses non
/// chiffrées sont refusées.
pub fn parse_address(input: &str) -> Result<ServerAddr, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("saisissez l'adresse du serveur".into());
    }
    let rest = if let Some(r) = input.strip_prefix("wss://").or_else(|| input.strip_prefix("https://")) {
        r
    } else if input.starts_with("ws://") || input.starts_with("http://") {
        return Err("connexion non chiffrée refusée : utilisez une adresse wss:// ou https://".into());
    } else if input.contains("://") {
        return Err("adresse invalide".into());
    } else {
        input
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let end = inner.find(']').ok_or("adresse IPv6 invalide")?;
        let host = &inner[..end];
        let port = match &inner[end + 1..] {
            "" => None,
            p => Some(p.strip_prefix(':').ok_or("adresse invalide")?),
        };
        (host.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (authority.to_string(), None),
        }
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err("adresse invalide".into());
    }
    let port = match port {
        None => synkeus_proto::DEFAULT_PORT,
        Some(p) => p.parse::<u16>().map_err(|_| format!("port invalide : {p}"))?,
    };
    let host_in_url = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.clone()
    };
    Ok(ServerAddr {
        url: format!("wss://{host_in_url}:{port}{path}"),
        key: format!("{host_in_url}:{port}"),
        host,
        port,
    })
}

/// Empreinte SHA-256 au format « AB:CD:… », comme l'affiche le serveur.
pub fn fingerprint(cert: &[u8]) -> String {
    Sha256::digest(cert)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

#[derive(Debug)]
pub enum ConnectError {
    /// Certificat non reconnu : l'utilisateur peut l'approuver après avoir
    /// comparé l'empreinte avec celle du serveur.
    Untrusted {
        fingerprint: String,
    },
    Other(String),
}

/// Accepte un certificat signé par une autorité reconnue, ou bien celui dont
/// l'empreinte a été approuvée par l'utilisateur (certificat auto-signé).
#[derive(Debug)]
struct Verifier {
    webpki: Arc<WebPkiServerVerifier>,
    pinned: Option<String>,
    rejected: Arc<Mutex<Option<String>>>,
    provider: Arc<CryptoProvider>,
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Untrusted { .. } => f.write_str("certificat du serveur non approuvé"),
            Self::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for ConnectError {}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fp = fingerprint(end_entity.as_ref());
        if self.pinned.as_deref() == Some(fp.as_str()) {
            return Ok(ServerCertVerified::assertion());
        }
        let result = self
            .webpki
            .verify_server_cert(end_entity, intermediates, server_name, ocsp, now);
        if result.is_err() {
            *self.rejected.lock().unwrap_or_else(|e| e.into_inner()) = Some(fp);
        }
        result
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// Ouvre la connexion chiffrée, après vérification du certificat.
async fn open(addr: &ServerAddr, pinned: Option<String>) -> Result<TlsStream<TcpStream>, ConnectError> {
    let other = |e: String| ConnectError::Other(e);
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let webpki = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .map_err(|e| other(e.to_string()))?;
    let rejected = Arc::new(Mutex::new(None));
    let verifier = Verifier {
        webpki,
        pinned,
        rejected: rejected.clone(),
        provider: provider.clone(),
    };
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| other(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();

    let tcp = tokio::time::timeout(
        Duration::from_secs(10),
        TcpStream::connect((addr.host.as_str(), addr.port)),
    )
    .await
    .map_err(|_| other("le serveur ne répond pas".into()))?
    .map_err(|e| other(format!("connexion impossible : {e}")))?;
    let _ = tcp.set_nodelay(true);
    let server_name = ServerName::try_from(addr.host.clone()).map_err(|_| other("nom de serveur invalide".into()))?;
    tokio_rustls::TlsConnector::from(Arc::new(tls))
        .connect(server_name, tcp)
        .await
        .map_err(|e| match rejected.lock().unwrap_or_else(|e| e.into_inner()).take() {
            Some(fingerprint) => ConnectError::Untrusted { fingerprint },
            None => other(format!("échec de la connexion sécurisée : {e}")),
        })
}

pub async fn connect(addr: &ServerAddr, pinned: Option<String>) -> Result<Ws, ConnectError> {
    let other = |e: String| ConnectError::Other(e);
    let stream = open(addr, pinned).await?;
    let ws_cfg = WebSocketConfig::default()
        .max_message_size(Some(synkeus_proto::MAX_MESSAGE_SIZE))
        .max_frame_size(Some(synkeus_proto::MAX_MESSAGE_SIZE));
    let (ws, _) = tokio_tungstenite::client_async_with_config(addr.url.as_str(), stream, Some(ws_cfg))
        .await
        .map_err(|e| other(format!("le serveur a refusé la connexion WebSocket : {e}")))?;
    Ok(ws)
}

/// Délai laissé au serveur pour envoyer la suite d'un fichier.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Fichier demandé au serveur, lu au fur et à mesure.
pub struct Download {
    stream: TlsStream<TcpStream>,
    /// Début du contenu, arrivé avec l'en-tête.
    start: Vec<u8>,
}

/// Demande un fichier au serveur ; `None` s'il ne l'a pas. HTTP/1.0 : le
/// contenu suit l'en-tête tel quel jusqu'à la fin de la connexion, même
/// derrière un proxy inverse.
pub async fn get(addr: &ServerAddr, pinned: Option<String>, path: &str) -> Result<Option<Download>, ConnectError> {
    let other = |e: String| ConnectError::Other(e);
    let mut stream = open(addr, pinned).await?;
    // Même préfixe que la connexion, si un proxy inverse en ajoute un.
    let base = addr.url.splitn(4, '/').nth(3).unwrap_or("").trim_end_matches('/');
    let base = if base.is_empty() {
        String::new()
    } else {
        format!("/{base}")
    };
    let request = format!(
        "GET {base}{path} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n",
        addr.key
    );
    let exchange = async {
        stream.write_all(request.as_bytes()).await?;
        let mut head = Vec::new();
        loop {
            if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                let start = head.split_off(end + 4);
                return Ok((head, start));
            }
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).await?;
            if n == 0 || head.len() > 16 * 1024 {
                return Err(std::io::Error::other("réponse illisible"));
            }
            head.extend_from_slice(&buf[..n]);
        }
    };
    let (head, start) = tokio::time::timeout(READ_TIMEOUT, exchange)
        .await
        .map_err(|_| other("le serveur ne répond pas".into()))?
        .map_err(|e| other(e.to_string()))?;
    match String::from_utf8_lossy(&head).split_whitespace().nth(1) {
        Some("200") => Ok(Some(Download { stream, start })),
        Some("404") => Ok(None),
        status => Err(other(format!("réponse {} du serveur", status.unwrap_or("illisible")))),
    }
}

impl Download {
    /// Suite du fichier ; vide à la fin.
    pub async fn next(&mut self) -> std::io::Result<Vec<u8>> {
        if !self.start.is_empty() {
            return Ok(std::mem::take(&mut self.start));
        }
        let mut buf = vec![0u8; 64 * 1024];
        let n = match tokio::time::timeout(READ_TIMEOUT, self.stream.read(&mut buf)).await {
            Err(_) => return Err(std::io::Error::other("le serveur ne répond plus")),
            // Beaucoup de proxys ferment sans prévenir : la taille et la somme
            // attendues disent si le fichier est complet.
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => 0,
            Ok(n) => n?,
        };
        buf.truncate(n);
        Ok(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let a = parse_address("exemple.org").unwrap();
        assert_eq!(a.url, "wss://exemple.org:8443/");
        assert_eq!(a.key, "exemple.org:8443");
        let a = parse_address("https://exemple.org/synkeus").unwrap();
        assert_eq!(a.url, "wss://exemple.org:8443/synkeus");
        let a = parse_address(" exemple.org:443 ").unwrap();
        assert_eq!((a.host.as_str(), a.port), ("exemple.org", 443));
        let a = parse_address("[::1]:9000").unwrap();
        assert_eq!(
            (a.host.as_str(), a.port, a.url.as_str()),
            ("::1", 9000, "wss://[::1]:9000/")
        );
        assert!(parse_address("ws://exemple.org").is_err());
        assert!(parse_address("http://exemple.org").is_err());
        assert!(parse_address("").is_err());
        assert!(parse_address("exemple.org:abc").is_err());
    }
}
