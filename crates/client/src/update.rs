//! Mise à jour de l'application de bureau : sur demande depuis l'interface,
//! ou par le service système. Le paquet vient du serveur relais ; sa
//! signature est vérifiée par le programme qui l'installe
//! ([`install_verified`]), quels que soient ses droits.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use synkeus_core::Core;
use synkeus_core::update::{self, CURRENT};
use synkeus_system::update as system;
#[cfg(not(windows))]
use tauri::Emitter;
use tauri::{AppHandle, Manager, State};

use crate::commands::{self, AppState, CmdResult, err};

/// Installe la mise à jour téléchargée dans le dossier donné.
pub const INSTALL_ARG: &str = "--install-update";

/// Vérifie la mise à jour téléchargée dans `dir` et l'installe, avec les
/// droits de ce processus.
pub fn install_verified(dir: &Path) -> Result<()> {
    let format = system::format().context("SynKeus n'a pas été installé par un paquet")?;
    system::install(&|protected| {
        let (version, package) = synkeus_update::take(dir, protected, format, CURRENT)?;
        tracing::info!("installation de la version {version}");
        Ok(package)
    })
}

/// Installe, en demandant les droits d'administration s'il les faut.
fn install(dir: &Path) -> Result<()> {
    let denied = |e: &anyhow::Error| {
        e.chain()
            .filter_map(|c| c.downcast_ref::<std::io::Error>())
            .any(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
    };
    // Une AppImage et, le plus souvent, une application macOS appartiennent
    // à la personne qui s'en sert.
    if matches!(system::format(), Some("appimage" | "dmg")) {
        match install_verified(dir) {
            Err(e) if cfg!(target_os = "macos") && denied(&e) => {}
            result => return result,
        }
    }
    let exe = std::env::current_exe()?;
    let args = [INSTALL_ARG.to_string(), dir.to_string_lossy().into_owned()];
    synkeus_system::machine::run_elevated(&exe, &args)
}

/// Télécharge et installe la nouvelle version, puis relance l'application.
#[tauri::command]
pub async fn install_update(app: AppHandle, state: State<'_, AppState>) -> CmdResult {
    let dir = synkeus_core::config::default_dir().join(DOWNLOAD_DIR);
    commands::download_update(&app, &state, &dir).await?;
    let from = dir.clone();
    let result = tokio::task::spawn_blocking(move || install(&from)).await.map_err(err)?;
    let _ = std::fs::remove_dir_all(&dir);
    result.map_err(|e| format!("Mise à jour : {e:#}."))?;
    #[cfg(target_os = "macos")]
    system::forget_permissions();
    leave(&app);
    Ok(())
}

/// Laisse la place à la nouvelle version, qui s'ouvre ensuite dans le même
/// état (fenêtre visible ou cachée).
fn leave(app: &AppHandle) {
    static LEAVING: AtomicBool = AtomicBool::new(false);
    if LEAVING.swap(true, Ordering::SeqCst) {
        return;
    }
    let hidden = !window_visible(app);
    #[cfg(windows)]
    {
        let args: &[&str] = if hidden {
            &[synkeus_system::session::HIDDEN_ARG]
        } else {
            &[]
        };
        if let Err(e) = system::reopen_later(args) {
            tracing::error!("SynKeus ne se rouvrira pas seul : {e:#}");
        }
        app.exit(0);
    }
    #[cfg(not(windows))]
    {
        if !hidden {
            app.restart();
        }
        match tauri::process::current_binary(&app.env()) {
            Ok(exe) => {
                let started = std::process::Command::new(exe)
                    .arg(synkeus_system::session::HIDDEN_ARG)
                    .spawn();
                if let Err(e) = started {
                    tracing::error!("relance de SynKeus : {e}");
                }
                app.exit(0);
            }
            Err(e) => tracing::error!("relance de SynKeus : {e}"),
        }
    }
}

fn window_visible(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .is_some_and(|w| w.is_visible().unwrap_or(true))
}

#[cfg(not(windows))]
fn modified(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// Suit les remplacements de l'application faits sans elle : par le service
/// système, ou par le gestionnaire de paquets.
pub fn watch(app: AppHandle) {
    std::thread::spawn(move || {
        // Cherché une seule fois : sous Linux, le chemin d'un programme
        // remplacé pendant qu'il tourne n'existe plus.
        #[cfg(not(windows))]
        let exe = synkeus_system::current_exe().unwrap_or_default();
        #[cfg(not(windows))]
        let installed = modified(&exe);
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let Some(state) = app.try_state::<AppState>() else {
                continue;
            };
            let session = state.core.snapshot().session.is_some();
            system::hold(session);
            #[cfg(windows)]
            {
                // L'installateur attend que l'application se ferme.
                if system::pending() {
                    return leave(&app);
                }
            }
            #[cfg(not(windows))]
            if !session && modified(&exe).is_some_and(|now| Some(now) != installed) {
                if !window_visible(&app) {
                    return leave(&app);
                }
                // On ne ferme pas une fenêtre sous les yeux de quelqu'un.
                let _ = app.emit("synkeus-update", serde_json::json!({ "installed": true }));
                std::thread::sleep(Duration::from_secs(60));
            }
        }
    });
}

// ---------------------------------------------------------------- service système

/// Première recherche après le démarrage du service, puis intervalle.
const FIRST_CHECK: Duration = Duration::from_secs(120);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// Délai avant de retenter une version dont l'installation n'a pas abouti.
const RETRY: Duration = Duration::from_secs(24 * 3600);
const DOWNLOAD_DIR: &str = "mise-a-jour";
const ATTEMPT_FILE: &str = "mise-a-jour.txt";

/// Mises à jour installées par le service lui-même, si l'option est choisie.
pub struct Automatic {
    /// Dossier de configuration de la machine, réservé à l'administration.
    dir: PathBuf,
    next: Instant,
    download: Option<Receiver<Result<Option<String>>>>,
    /// Version téléchargée, qui attend la fin des sessions.
    ready: Option<String>,
}

impl Automatic {
    pub fn new(dir: &Path) -> Self {
        // Reste de la mise à jour précédente, déjà recopié pour l'installation.
        let _ = std::fs::remove_dir_all(dir.join(DOWNLOAD_DIR));
        Self {
            dir: dir.to_path_buf(),
            next: Instant::now() + FIRST_CHECK,
            download: None,
            ready: None,
        }
    }

    fn files(&self) -> PathBuf {
        self.dir.join(DOWNLOAD_DIR)
    }

    /// À appeler régulièrement. `busy` : l'agent est en session.
    pub fn tick(&mut self, core: &Arc<Core>, busy: bool) {
        if let Some(download) = &self.download {
            match download.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(Ok(found)) => self.ready = found,
                Ok(Err(e)) => tracing::warn!("recherche de mise à jour : {e:#}"),
                Err(TryRecvError::Disconnected) => {}
            }
            self.download = None;
        }
        if let Some(version) = &self.ready {
            if busy || system::held() {
                return;
            }
            tracing::info!("mise à jour automatique vers la version {version}");
            // Noté avant : le service redémarre pendant l'installation.
            let noted = std::fs::write(self.dir.join(ATTEMPT_FILE), version);
            if let Err(e) = noted.map_err(Into::into).and_then(|()| start_install(&self.files())) {
                tracing::error!("mise à jour automatique : {e:#}");
            }
            self.ready = None;
            return;
        }
        if Instant::now() < self.next {
            return;
        }
        self.next = Instant::now() + CHECK_EVERY;
        let Some(format) = system::format() else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        let (core, files, attempt) = (core.clone(), self.files(), self.dir.join(ATTEMPT_FILE));
        std::thread::spawn(move || {
            let found = core.block_on(async {
                let cfg = core.config();
                let Some(found) = update::find(&cfg, format, CURRENT).await? else {
                    return Ok(None);
                };
                if recently_tried(&attempt, &found.catalog.version) {
                    return Ok(None);
                }
                update::download(&cfg, &found, &files, |_| {}).await?;
                Ok(Some(found.catalog.version))
            });
            let _ = tx.send(found);
        });
        self.download = Some(rx);
    }
}

fn recently_tried(file: &Path, version: &str) -> bool {
    let recent = || Some(std::fs::metadata(file).ok()?.modified().ok()?.elapsed().ok()? < RETRY);
    std::fs::read_to_string(file).is_ok_and(|v| v.trim() == version) && recent().unwrap_or(false)
}

/// Lance l'installation hors du service, qui s'arrête pendant ce temps.
fn start_install(files: &Path) -> Result<()> {
    let exe = std::env::current_exe()?;
    let mut command = if cfg!(target_os = "linux") {
        let mut c = std::process::Command::new("systemd-run");
        c.args(["--quiet", "--collect", "--unit=synkeus-maj"]).arg(exe);
        c
    } else {
        std::process::Command::new(exe)
    };
    let status = command.arg(INSTALL_ARG).arg(files).status()?;
    anyhow::ensure!(status.success(), "l'installation n'a pas pu commencer ({status})");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_version_is_not_retried_at_once() {
        let file = std::env::temp_dir().join(format!("synkeus-essai-maj-{}", std::process::id()));
        assert!(!recently_tried(&file, "0.11.0"));
        std::fs::write(&file, "0.11.0").unwrap();
        assert!(recently_tried(&file, "0.11.0"));
        assert!(!recently_tried(&file, "0.11.1"), "la suivante, elle, est essayée");
        let old = std::time::SystemTime::now() - RETRY - Duration::from_secs(1);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(!recently_tried(&file, "0.11.0"));
        std::fs::remove_file(file).unwrap();
    }
}
