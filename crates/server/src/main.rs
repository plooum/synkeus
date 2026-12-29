//! Serveur relais Synkeus : attribue les numéros, met les appareils en
//! relation et relaie les sessions de prise en main.

mod access;
mod config;
mod conn;
mod http;
mod hub;
mod ids;
mod maj;
mod secret;
mod setup;
mod tls;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

use crate::config::{Args, Config};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let args = Args::parse();
    if args.hash_password {
        return config::print_hash();
    }
    if args.hash_config {
        return config::hash_config(&args);
    }
    if args.reset_setup {
        return config::reset_setup(&args);
    }
    if let Some(target) = args.setup_target() {
        setup::run(target).await?;
    }
    let cfg = Arc::new(Config::load(args)?);
    std::fs::create_dir_all(&cfg.data_dir)
        .with_context(|| format!("création du dossier {}", cfg.data_dir.display()))?;
    let tls = tls::load(&cfg.tls, &cfg.data_dir)?;
    let ids = ids::IdRegistry::load(&cfg.data_dir.join("ids.json"), cfg.id_length)?;
    let known = ids.len();
    let hub = hub::Hub::new(ids);
    let passwords = Arc::new(access::ClientPasswords::load(
        &cfg.data_dir.join("mots-de-passe.json"),
        cfg.password.clone(),
        cfg.admin_password.clone(),
    )?);

    let listener = TcpListener::bind(cfg.listen)
        .await
        .with_context(|| format!("écoute sur {}", cfg.listen))?;

    tracing::info!(
        "Synkeus serveur {} à l'écoute sur {}",
        env!("CARGO_PKG_VERSION"),
        cfg.listen
    );
    tracing::info!(
        "numéros à {} chiffres, {known} appareil(s) connu(s), {} mot(s) de passe client{}",
        cfg.id_length,
        passwords.count(),
        if cfg.password.is_some() {
            " + celui du fichier de configuration"
        } else {
            ""
        }
    );
    if passwords.is_open() {
        tracing::warn!("aucun mot de passe client : n'importe qui peut se connecter à ce serveur");
    }
    match &tls {
        None => tracing::warn!("TLS désactivé : à n'utiliser que derrière un proxy inverse HTTPS"),
        Some(t) if t.self_signed => {
            tracing::info!("certificat auto-signé, empreinte SHA-256 : {}", t.fingerprint);
            tracing::info!("vérifiez que les clients affichent cette même empreinte avant de lui faire confiance");
        }
        Some(t) => tracing::info!("certificat TLS chargé, empreinte SHA-256 : {}", t.fingerprint),
    }
    let acceptor = tls.map(|t| t.acceptor);
    if cfg.admin_password.is_some() {
        tracing::info!("tableau de bord : https://<ce serveur>:{}/", cfg.listen.port());
    } else {
        tracing::info!("tableau de bord désactivé : définissez admin_password pour l'activer");
    }
    let updates = maj::Updates::new(&cfg.data_dir);
    match updates.catalog() {
        Some(c) => tracing::info!("mise à jour proposée aux applications : version {}", c.version),
        None => tracing::info!(
            "aucune mise à jour proposée aux applications ({})",
            updates.dir().display()
        ),
    }
    let shared = Arc::new(http::Shared {
        hub,
        cfg: cfg.clone(),
        admin: http::Admin::default(),
        passwords,
        updates,
    });

    loop {
        let (tcp, addr) = tokio::select! {
            res = listener.accept() => match res {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!("accept : {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
            _ = tokio::signal::ctrl_c() => {
                tracing::info!("arrêt demandé");
                return Ok(());
            }
        };
        let _ = tcp.set_nodelay(true);
        let shared = shared.clone();
        let acceptor = acceptor.clone();
        let addr = addr.to_string();
        tokio::spawn(async move {
            match acceptor {
                None => http::serve(tcp, addr, shared).await,
                // Adresse saisie sans « https:// » dans un navigateur.
                Some(_) if !tls::starts_tls(&tcp).await => http::redirect(tcp).await,
                Some(acceptor) => match tokio::time::timeout(Duration::from_secs(10), acceptor.accept(tcp)).await {
                    Ok(Ok(stream)) => http::serve(stream, addr, shared).await,
                    Ok(Err(e)) => tracing::debug!("{addr} : poignée de main TLS échouée : {e}"),
                    Err(_) => tracing::debug!("{addr} : poignée de main TLS trop lente"),
                },
            }
        });
    }
}
