//! Chargement ou génération du certificat TLS du serveur.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};

use crate::config::TlsMode;

pub struct Loaded {
    pub acceptor: tokio_rustls::TlsAcceptor,
    /// Empreinte SHA-256 du certificat, à comparer côté client.
    pub fingerprint: String,
    pub self_signed: bool,
}

pub fn load(mode: &TlsMode, data_dir: &Path) -> Result<Option<Loaded>> {
    let (certs, key, self_signed) = match mode {
        TlsMode::Off => return Ok(None),
        TlsMode::Files { cert, key } => {
            let (c, k) = read_pem(cert, key)?;
            (c, k, false)
        }
        TlsMode::SelfSigned { names } => {
            let cert = data_dir.join("self-signed-cert.pem");
            let key = data_dir.join("self-signed-key.pem");
            if !cert.exists() || !key.exists() {
                generate(names, &cert, &key)?;
            }
            let (c, k) = read_pem(&cert, &key)?;
            (c, k, true)
        }
    };

    let fingerprint = fingerprint(
        certs
            .first()
            .ok_or_else(|| anyhow!("aucun certificat dans le fichier PEM"))?,
    );
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("certificat ou clé TLS invalide")?;
    Ok(Some(Loaded {
        acceptor: tokio_rustls::TlsAcceptor::from(Arc::new(config)),
        fingerprint,
        self_signed,
    }))
}

fn read_pem(cert: &Path, key: &Path) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let certs = CertificateDer::pem_file_iter(cert)
        .with_context(|| format!("lecture du certificat {}", cert.display()))?
        .collect::<Result<Vec<_>, _>>()
        .with_context(|| format!("certificat invalide : {}", cert.display()))?;
    let key = PrivateKeyDer::from_pem_file(key).with_context(|| format!("clé privée invalide : {}", key.display()))?;
    Ok((certs, key))
}

fn generate(names: &[String], cert_path: &Path, key_path: &Path) -> Result<()> {
    if let Some(dir) = cert_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let certified = rcgen::generate_simple_self_signed(names.to_vec()).context("génération du certificat")?;
    std::fs::write(cert_path, certified.cert.pem())?;
    write_private(key_path, certified.signing_key.serialize_pem().as_bytes())?;
    tracing::info!("certificat auto-signé généré dans {}", cert_path.display());
    Ok(())
}

/// Le client commence-t-il une connexion TLS ? Lu sans rien consommer.
pub async fn starts_tls(tcp: &tokio::net::TcpStream) -> bool {
    let mut first = [0u8; 1];
    let peek = tokio::time::timeout(std::time::Duration::from_secs(10), tcp.peek(&mut first));
    // 22 : message « handshake », le premier de TLS.
    !matches!(peek.await, Ok(Ok(1)) if first[0] != 22)
}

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
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, data)?;
        Ok(())
    }
}

/// Empreinte SHA-256 au format « AB:CD:… ».
pub fn fingerprint(cert: &CertificateDer<'_>) -> String {
    let digest = Sha256::digest(cert.as_ref());
    digest.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}
