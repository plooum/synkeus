//! Modes sans fenêtre de l'exécutable, pour le service système :
//!
//! * `--service --config-dir <dossier>` : superviseur (lancé par le système) ;
//! * `--agent --config-dir <dossier>` : agent, lancé par le superviseur dans
//!   la session graphique active ;
//! * `--install-system-service <fichier>` / `--uninstall-system-service` :
//!   installation, relancée avec les droits d'administration par l'interface ;
//! * `--system-service-cursors <hide|show>` : réglage du service installé
//!   (mêmes droits) ; `--system-service-updates <on|off>` : de même ;
//! * `--install-update <dossier>` : installe la mise à jour téléchargée, après
//!   vérification (voir [`crate::update`]) ;
//! * `--run-update`, `--finish-update` : étapes suivantes, sous Windows.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use anyhow::{Context, Result};
use synkeus_core::config::{self, Config};
use synkeus_core::{Core, Event};
use synkeus_system::machine::{self, AgentStatus};

use crate::update;

pub const INSTALL_ARG: &str = "--install-system-service";
pub const UNINSTALL_ARG: &str = "--uninstall-system-service";
pub const CURSORS_ARG: &str = "--system-service-cursors";
pub const UPDATES_ARG: &str = "--system-service-updates";

/// Mode demandé sur la ligne de commande, s'il ne s'agit pas de l'interface.
pub enum Mode {
    Service(PathBuf),
    Agent(PathBuf),
    Install(PathBuf),
    Uninstall,
    /// Cacher les flèches des contrôleurs sur l'écran.
    HideCursors(bool),
    /// Le service installe lui-même les mises à jour.
    AutoUpdate(bool),
    InstallUpdate(PathBuf),
    #[cfg(windows)]
    RunUpdate(PathBuf),
    /// Arguments de l'application à rouvrir.
    #[cfg(windows)]
    FinishUpdate(Vec<String>),
}

pub fn mode(args: &[String]) -> Option<Mode> {
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from)
    };
    let config_dir = || value(machine::CONFIG_DIR_ARG).unwrap_or_else(machine::config_dir);
    #[cfg(windows)]
    {
        use synkeus_system::update::{FINISH_ARG, RUN_ARG};
        if let Some(package) = value(RUN_ARG) {
            return Some(Mode::RunUpdate(package));
        }
        if let Some(i) = args.iter().position(|a| a == FINISH_ARG) {
            return Some(Mode::FinishUpdate(args[i + 1..].to_vec()));
        }
    }
    if let Some(dir) = value(update::INSTALL_ARG) {
        Some(Mode::InstallUpdate(dir))
    } else if args.iter().any(|a| a == machine::SERVICE_ARG) {
        Some(Mode::Service(config_dir()))
    } else if args.iter().any(|a| a == machine::AGENT_ARG) {
        Some(Mode::Agent(config_dir()))
    } else if let Some(file) = value(INSTALL_ARG) {
        Some(Mode::Install(file))
    } else if args.iter().any(|a| a == UNINSTALL_ARG) {
        Some(Mode::Uninstall)
    } else if let Some(choice) = value(UPDATES_ARG) {
        Some(Mode::AutoUpdate(choice.as_os_str() == "on"))
    } else {
        value(CURSORS_ARG).map(|choice| Mode::HideCursors(choice.as_os_str() != "show"))
    }
}

/// Exécute le mode demandé ; renvoie le code de sortie du processus.
pub fn run(mode: Mode) -> i32 {
    let result = match mode {
        Mode::Service(dir) => synkeus_system::current_exe()
            .context("exécutable introuvable")
            .and_then(|exe| machine::run_supervisor(&exe, &dir)),
        Mode::Agent(dir) => run_agent(&dir),
        Mode::Install(file) => install(&file),
        Mode::Uninstall => uninstall(),
        Mode::HideCursors(hide) => change_service(|cfg| cfg.hide_cursors = Some(hide)),
        Mode::AutoUpdate(enabled) => change_service(|cfg| cfg.auto_update = enabled),
        Mode::InstallUpdate(dir) => update::install_verified(&dir),
        #[cfg(windows)]
        Mode::RunUpdate(package) => synkeus_system::update::run(&package),
        #[cfg(windows)]
        Mode::FinishUpdate(args) => synkeus_system::update::finish(&args),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("{e:#}");
            eprintln!("Synkeus : {e:#}");
            1
        }
    }
}

/// Réglages transmis par l'interface à l'installation privilégiée.
/// `hide_cursors` : choix fait pour le service, distinct de celui de
/// l'application ; `auto_update` ne concerne que lui.
pub fn setup_for_machine(user: &Config, hide_cursors: bool, auto_update: bool) -> Config {
    Config {
        auto_update,
        hide_cursors: Some(hide_cursors),
        server_address: user.server_address.clone(),
        server_key: user.server_key.clone(),
        trusted_certificates: user.trusted_certificates.clone(),
        unattended_password_hash: user.unattended_password_hash.clone(),
        video: user.video.clone(),
        share_clipboard: user.share_clipboard,
        ..Config::default()
    }
}

/// Installation (droits d'administration) : configuration de la machine,
/// puis inscription et démarrage du service.
fn install(setup_file: &Path) -> Result<()> {
    let setup: Config = serde_json::from_slice(&std::fs::read(setup_file).context("lecture des réglages")?)
        .context("réglages illisibles")?;
    anyhow::ensure!(
        !setup.unattended_password_hash.is_empty(),
        "un mot de passe d'accès sans surveillance est nécessaire"
    );
    let dir = machine::prepare_config_dir()?;
    // Une configuration existante garde son numéro (clé de l'appareil).
    let existing = config::load(&dir)?;
    let cfg = Config {
        device_key: existing.device_key,
        unattended: true,
        auto_connect: true,
        close_to_tray: false,
        // macOS : l'agent tourne sous l'identité de la personne connectée, et
        // dépose les fichiers dans ses Téléchargements.
        download_dir: if cfg!(target_os = "macos") {
            String::new()
        } else {
            dir.join("Fichiers reçus").to_string_lossy().into_owned()
        },
        ..setup
    };
    config::save(&dir, &cfg)?;
    let exe = synkeus_system::current_exe()?;
    machine::install(&exe)
}

/// Change un réglage du service installé (droits d'administration) : le reste
/// de sa configuration ne change pas. Le service redémarre pour en tenir
/// compte.
fn change_service(change: impl FnOnce(&mut Config)) -> Result<()> {
    anyhow::ensure!(machine::status().installed, "le service système n'est pas installé");
    let dir = machine::prepare_config_dir()?;
    let mut cfg = config::load(&dir)?;
    change(&mut cfg);
    config::save(&dir, &cfg)?;
    machine::install(&synkeus_system::current_exe()?)
}

/// Désinstallation (droits d'administration). Le numéro du service tient à
/// sa clé d'appareil : seule elle est gardée, pour qu'une réinstallation
/// (mise à jour de Synkeus, par exemple) retrouve le même numéro et que les
/// carnets d'adresses qui l'ont enregistré restent valables.
fn uninstall() -> Result<()> {
    let key = config::saved_device_key(&machine::config_dir());
    machine::uninstall()?;
    if let Some(key) = key {
        config::keep_only_device_key(&machine::prepare_config_dir()?, key)?;
    }
    Ok(())
}

/// Intervalle, au plus, entre deux vérifications de la session affichée.
const SESSION_RECHECK: Duration = Duration::from_secs(2);

fn executable_date() -> Option<std::time::SystemTime> {
    std::env::current_exe().ok()?.metadata().ok()?.modified().ok()
}

/// Agent sans fenêtre : hôte en accès sans surveillance uniquement.
fn run_agent(dir: &Path) -> Result<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let core = Arc::new(Core::start(dir.to_path_buf(), move |e| drop(tx.send(e)), |_| {})?);
    core.set_system_service();
    let auto_update = core.config().auto_update;
    let mut automatic = (auto_update && !cfg!(target_os = "macos")).then(|| update::Automatic::new(dir));
    let mut status = AgentStatus {
        status: "connecting".into(),
        hide_cursors: Some(core.hides_cursors()),
        auto_update: Some(auto_update),
        permissions: synkeus_system::permissions(false),
        ..Default::default()
    };
    machine::write_status(dir, &status);
    // macOS lance un agent dans chaque session ouverte : seul celui de la
    // session affichée se connecte, puisqu'ils partagent le même numéro.
    let mut active = synkeus_system::session_on_console();
    if active {
        core.connect_server();
    }
    let mut permissions = synkeus_system::permissions(active);
    let version = executable_date();
    loop {
        let event = match rx.recv_timeout(SESSION_RECHECK) {
            Ok(event) => event,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {
                let on_console = synkeus_system::session_on_console();
                if on_console != active {
                    active = on_console;
                    if active {
                        tracing::info!("session de nouveau affichée : connexion");
                        core.connect_server();
                    } else {
                        tracing::info!("autre session affichée : déconnexion");
                        core.disconnect_server();
                    }
                }
                // Application remplacée par une autre version : launchd relance
                // l'agent, avec la nouvelle. (Sous Windows, l'installateur
                // s'en charge.)
                if cfg!(target_os = "macos") && status.session.is_none() && executable_date() != version {
                    tracing::info!("nouvelle version installée : l'agent redémarre");
                    return Ok(());
                }
                if let Some(automatic) = &mut automatic {
                    automatic.tick(&core, status.session.is_some());
                }
                let now = synkeus_system::permissions(false);
                if active && now != permissions {
                    permissions = now;
                    status.permissions = now;
                    machine::write_status(dir, &status);
                }
                continue;
            }
        };
        match event {
            Event::Registered { id } => {
                tracing::info!("service système : numéro {id}");
                status.id = Some(id);
            }
            Event::ServerStatus { status: s, message, .. } => {
                status.status = serde_json::to_value(s)
                    .ok()
                    .and_then(|v| v.as_str().map(String::from))
                    .unwrap_or_default();
                status.message = message;
                if status.status != "connected" {
                    status.session = None;
                }
            }
            // Personne ne peut accepter une demande devant l'agent.
            Event::IncomingRequest {
                request_id,
                from_id,
                from_name,
                ..
            } => {
                tracing::info!("demande de {from_id} « {from_name} » sans mot de passe : refusée");
                core.refuse(request_id, synkeus_proto::RefuseReason::PasswordRequired);
                continue;
            }
            Event::SessionStarted { peer_id, peer_name, .. } => {
                tracing::info!("session avec {peer_id} « {peer_name} »");
                status.session = Some(peer_id);
            }
            Event::SessionEnded { .. } => status.session = None,
            Event::CertificateUntrusted { .. } => {
                status.status = "error".into();
                status.message =
                    Some("Certificat du serveur changé : réinstallez le service système depuis l'application.".into());
            }
            _ => continue,
        }
        // L'état publié est celui de la session affichée.
        if active {
            machine::write_status(dir, &status);
        }
    }
}
