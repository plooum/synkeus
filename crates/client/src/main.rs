//! Application de bureau Synkeus : interface Tauri au-dessus de `synkeus-core`.

#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod agent;
mod commands;
mod update;

use std::sync::{Arc, Mutex};

use serde::Serialize;
use synkeus_core::{Core, Event, format_id};
use synkeus_system::machine;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, State, UserAttentionType, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_opener::OpenerExt;

use commands::{AppState, CmdResult, err};

const TRAY_ID: &str = "synkeus";

/// Sélecteur de fichiers natif : renvoie les chemins choisis (vide si annulé).
#[tauri::command]
async fn pick_files(app: AppHandle) -> CmdResult<Vec<String>> {
    const TITLE: &str = "Fichiers à envoyer";
    #[cfg(target_os = "linux")]
    {
        // GTK ne s'utilise que depuis le fil principal.
        let (tx, rx) = tokio::sync::oneshot::channel();
        let window = app.get_webview_window("main");
        app.run_on_main_thread(move || {
            use gtk::prelude::*;
            let parent = window.and_then(|w| w.gtk_window().ok());
            let dialog = gtk::FileChooserNative::new(
                Some(TITLE),
                parent.as_ref(),
                gtk::FileChooserAction::Open,
                Some("Envoyer"),
                Some("Annuler"),
            );
            dialog.set_select_multiple(true);
            let files = if dialog.run() == gtk::ResponseType::Accept {
                dialog
                    .filenames()
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect()
            } else {
                Vec::new()
            };
            let _ = tx.send(files);
        })
        .map_err(err)?;
        rx.await.map_err(err)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut dialog = rfd::AsyncFileDialog::new().set_title(TITLE);
        if let Some(w) = app.get_webview_window("main") {
            dialog = dialog.set_parent(&w);
        }
        let files = dialog.pick_files().await.unwrap_or_default();
        Ok(files
            .into_iter()
            .map(|f| f.path().to_string_lossy().into_owned())
            .collect())
    }
}

/// Ouvre le dossier des fichiers reçus dans le gestionnaire de fichiers.
#[tauri::command]
fn open_download_dir(app: AppHandle, state: State<'_, AppState>) -> CmdResult {
    let dir = state.core.download_dir();
    std::fs::create_dir_all(&dir).map_err(err)?;
    app.opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(err)
}

/// Montre un fichier reçu dans le gestionnaire de fichiers. Seuls les
/// fichiers du dossier de réception sont acceptés.
#[tauri::command]
fn reveal_file(app: AppHandle, state: State<'_, AppState>, path: String) -> CmdResult {
    let dir = state.core.download_dir().canonicalize().map_err(err)?;
    let file = std::path::Path::new(&path).canonicalize().map_err(err)?;
    if !file.starts_with(&dir) {
        return Err("Ce fichier n'est pas dans le dossier des fichiers reçus.".into());
    }
    app.opener().reveal_item_in_dir(file).map_err(err)
}

/// Demande les autorisations manquantes à macOS, et ouvre la page des
/// Réglages Système de celle voulue (`screen` ou `input`).
#[tauri::command]
fn ask_permission(app: AppHandle, which: &str) -> CmdResult {
    synkeus_system::permissions(true);
    let page = match which {
        "screen" => "Privacy_ScreenCapture",
        _ => "Privacy_Accessibility",
    };
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{page}");
    app.opener().open_url(url, None::<&str>).map_err(err)
}

/// macOS ne donne l'autorisation d'enregistrer l'écran qu'au lancement.
#[tauri::command]
fn restart(app: AppHandle) {
    app.restart();
}

/// État des services (session et système), pour l'interface.
#[derive(Serialize)]
struct ServiceState {
    session: bool,
    system: machine::ServiceStatus,
    system_supported: bool,
}

#[tauri::command]
fn get_service_state() -> ServiceState {
    ServiceState {
        session: synkeus_system::session::is_installed(),
        system: machine::status(),
        system_supported: cfg!(any(target_os = "linux", target_os = "windows", target_os = "macos")),
    }
}

/// Installe ou désinstalle le service de session (démarrage automatique).
#[tauri::command]
fn set_session_service(enabled: bool) -> CmdResult<ServiceState> {
    if enabled {
        let exe = synkeus_system::current_exe().map_err(err)?;
        synkeus_system::session::install(&exe).map_err(err)?;
    } else {
        synkeus_system::session::uninstall().map_err(err)?;
    }
    Ok(get_service_state())
}

/// Installe le service système : les réglages de cet appareil (serveur,
/// certificat, mot de passe d'accès sans surveillance) sont transmis à
/// l'installation, relancée avec les droits d'administration.
#[tauri::command]
async fn install_system_service(
    state: State<'_, AppState>,
    hide_cursors: bool,
    auto_update: bool,
) -> CmdResult<ServiceState> {
    let cfg = state.core.config();
    if cfg.server_address.trim().is_empty() {
        return Err("Indiquez d'abord l'adresse du serveur.".into());
    }
    if state.core.server_password_is_clear() {
        // Le service aurait à enregistrer le mot de passe en clair.
        return Err(
            "Connectez-vous d'abord au serveur : le service système a besoin d'une clé qu'il fournit (serveur à jour nécessaire)."
                .into(),
        );
    }
    if cfg.unattended_password_hash.is_empty() {
        return Err(
            "Choisissez d'abord un mot de passe d'accès sans surveillance (mode « Sans surveillance » ci-dessus) : c'est lui qui protège le service système."
                .into(),
        );
    }
    let exe = synkeus_system::current_exe().map_err(err)?;
    machine::check_executable(&exe).map_err(|e| format!("{e:#}."))?;
    let setup = serde_json::to_vec(&agent::setup_for_machine(&cfg, hide_cursors, auto_update)).map_err(err)?;
    let path = std::env::temp_dir().join(format!("synkeus-installation-{}.json", std::process::id()));
    write_private(&path, &setup).map_err(err)?;
    let args = vec![agent::INSTALL_ARG.to_string(), path.to_string_lossy().into_owned()];
    let result = tokio::task::spawn_blocking(move || machine::run_elevated(&exe, &args)).await;
    let _ = std::fs::remove_file(&path);
    result
        .map_err(err)?
        .map_err(|e| format!("Installation du service système : {e:#}."))?;
    Ok(get_service_state())
}

/// Montre ou cache les flèches des contrôleurs du service déjà installé.
#[tauri::command]
async fn set_system_service_cursors(hide: bool) -> CmdResult<ServiceState> {
    set_system_service(agent::CURSORS_ARG, if hide { "hide" } else { "show" }).await
}

/// Le service déjà installé installe, ou non, les mises à jour lui-même.
#[tauri::command]
async fn set_system_service_updates(enabled: bool) -> CmdResult<ServiceState> {
    set_system_service(agent::UPDATES_ARG, if enabled { "on" } else { "off" }).await
}

async fn set_system_service(option: &str, value: &str) -> CmdResult<ServiceState> {
    let exe = synkeus_system::current_exe().map_err(err)?;
    let args = vec![option.to_string(), value.to_string()];
    tokio::task::spawn_blocking(move || machine::run_elevated(&exe, &args))
        .await
        .map_err(err)?
        .map_err(|e| format!("Réglage du service système : {e:#}."))?;
    Ok(get_service_state())
}

#[tauri::command]
async fn uninstall_system_service() -> CmdResult<ServiceState> {
    let exe = synkeus_system::current_exe().map_err(err)?;
    let args = vec![agent::UNINSTALL_ARG.to_string()];
    tokio::task::spawn_blocking(move || machine::run_elevated(&exe, &args))
        .await
        .map_err(err)?
        .map_err(|e| format!("Désinstallation du service système : {e:#}."))?;
    Ok(get_service_state())
}

/// Écrit un fichier lisible par son seul propriétaire.
fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(data)
}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn update_tray(app: &AppHandle, text: &str) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(text));
    }
}

fn on_core_event(app: &AppHandle, event: &Event) {
    match event {
        Event::Registered { id } => update_tray(app, &format!("SynKeus — n° {}", format_id(id))),
        Event::IncomingRequest { .. } | Event::ChatMessage { from_me: false, .. } => {
            show_window(app);
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.request_user_attention(Some(UserAttentionType::Critical));
            }
        }
        Event::SessionStarted {
            peer_id,
            peer_name,
            role,
            ..
        } => {
            let what = match role {
                synkeus_proto::Role::Host => "écran partagé avec",
                synkeus_proto::Role::Viewer => "contrôle de",
            };
            let who = if peer_name.is_empty() {
                format_id(peer_id)
            } else {
                format!("{peer_name} ({})", format_id(peer_id))
            };
            update_tray(app, &format!("SynKeus — {what} {who}"));
        }
        Event::ServerStatus {
            status: synkeus_core::ServerStatus::Disconnected,
            ..
        } => update_tray(app, "SynKeus — déconnecté"),
        _ => {}
    }
    let _ = app.emit("synkeus", event);
}

/// Rouverte après une mise à jour que l'installateur n'a pas pu terminer ?
#[tauri::command]
fn update_failed() -> bool {
    std::env::args().any(|a| a == synkeus_system::update::FAILED_ARG)
}

fn hidden(args: &[String]) -> bool {
    args.iter().any(|a| a == synkeus_system::session::HIDDEN_ARG)
}

fn main() {
    synkeus_system::init_process();
    let args: Vec<String> = std::env::args().collect();
    let mode = agent::mode(&args);
    let default_filter = if mode.is_some() { "info" } else { "warn,synkeus=info" };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default_filter)),
        )
        .init();
    // Modes sans fenêtre : service système, agent, installation.
    if let Some(mode) = mode {
        std::process::exit(synkeus_system::run_headless(move || agent::run(mode)));
    }
    // `--hidden` : démarrage directement dans la zone de notification.
    let start_hidden = hidden(&args);
    synkeus_system::stay_responsive();

    let builder = tauri::Builder::default();
    // Une seule SynKeus par session : relancée, elle montre sa fenêtre. Deux
    // auraient le même numéro et se le disputeraient auprès du serveur. Avec
    // un dossier de configuration à part, c'est un autre appareil. (macOS
    // réactive de lui-même une application déjà lancée ; plus bas,
    // `on_show_request` pour le cas où il s'adresse au service système.)
    #[cfg(windows)]
    let builder = if std::env::var_os("SYNKEUS_CONFIG_DIR").is_none() {
        builder.plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !hidden(&args) {
                show_window(app);
            }
        }))
    } else {
        builder
    };
    let app = builder
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::connect_server,
            commands::disconnect_server,
            commands::save_preferences,
            commands::trust_certificate,
            commands::request_session,
            commands::cancel_request,
            commands::respond,
            commands::end_session,
            commands::end_controller,
            commands::send_input,
            commands::set_unattended,
            commands::set_hide_cursors,
            set_system_service_cursors,
            set_system_service_updates,
            commands::check_update,
            update::install_update,
            update_failed,
            commands::subscribe_frames,
            commands::send_chat,
            commands::send_files,
            commands::cancel_transfer,
            commands::set_share_clipboard,
            open_download_dir,
            reveal_file,
            pick_files,
            commands::set_video_decoders,
            commands::request_keyframe,
            get_service_state,
            set_session_service,
            install_system_service,
            uninstall_system_service,
            commands::set_device_name,
            commands::edit_address_book,
            commands::get_permissions,
            ask_permission,
            restart,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let frames: Arc<Mutex<Option<Channel<InvokeResponseBody>>>> = Arc::default();
            let frame_sink = frames.clone();
            let core = Core::start(
                synkeus_core::config::default_dir(),
                move |event| on_core_event(&handle, &event),
                move |frame| {
                    if let Some(ch) = frame_sink.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                        let _ = ch.send(InvokeResponseBody::Raw(frame.to_vec()));
                    }
                },
            )?;
            let cfg = core.config();
            if cfg.auto_connect && !cfg.server_address.trim().is_empty() {
                core.connect_server();
            }
            app.manage(AppState { core, frames });

            // Icône de la zone de notification.
            let show = MenuItem::with_id(app, "show", "Afficher SynKeus", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            TrayIconBuilder::with_id(TRAY_ID)
                .icon(app.default_window_icon().cloned().expect("icône de l'application"))
                .tooltip("SynKeus")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => show_window(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_window(tray.app_handle());
                    }
                })
                .build(app)?;

            // La fenêtre est créée après l'enregistrement de l'état, que
            // l'interface interroge dès son chargement.
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("SynKeus")
                .inner_size(1040.0, 720.0)
                .min_inner_size(760.0, 560.0)
                .visible(!start_hidden)
                .build()?;
            update::watch(app.handle().clone());
            #[cfg(target_os = "macos")]
            {
                let handle = app.handle().clone();
                synkeus_system::macos::on_show_request(move || show_window(&handle));
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if state.core.config().close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    window.app_handle().exit(0);
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("erreur au lancement de SynKeus");
    app.run(|app, event| match event {
        // Clic sur l'icône du Dock alors que la fenêtre est cachée.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => show_window(app),
        // Une session en cours relâche les touches avant de disparaître.
        RunEvent::Exit => {
            if let Some(state) = app.try_state::<AppState>() {
                state.core.disconnect_server();
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        _ => {}
    });
}
