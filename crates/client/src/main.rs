//! Application de bureau Synkeus : interface Tauri au-dessus de `synkeus-core`.

#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod agent;

use std::sync::{Arc, Mutex};

use serde::Serialize;
use synkeus_core::{AddressBook, BookEdit, Core, Event, Snapshot, format_id};
use synkeus_proto::PeerMsg;
use synkeus_system::machine;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, State, UserAttentionType, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_opener::OpenerExt;

const TRAY_ID: &str = "synkeus";

struct AppState {
    core: Core,
    frames: Arc<Mutex<Option<Channel<InvokeResponseBody>>>>,
}

/// Réglages présentés à l'interface (sans l'empreinte du mot de passe).
#[derive(Serialize)]
struct UiConfig {
    server_address: String,
    auto_connect: bool,
    close_to_tray: bool,
    last_remote_id: String,
    unattended: bool,
    has_unattended_password: bool,
    hide_cursors: bool,
    share_clipboard: bool,
    download_dir: String,
    /// Nom choisi pour cet appareil (vide : nom de l'ordinateur).
    device_name: String,
    /// Nom de l'ordinateur, proposé par défaut.
    host_name: String,
}

#[derive(Serialize)]
struct UiState {
    version: &'static str,
    config: UiConfig,
    snapshot: Snapshot,
    address_book: AddressBook,
}

type CmdResult<T = ()> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
fn get_state(state: State<'_, AppState>) -> UiState {
    let c = state.core.config();
    let hide_cursors = c.hides_cursors(false);
    UiState {
        version: env!("CARGO_PKG_VERSION"),
        config: UiConfig {
            server_address: c.server_address,
            auto_connect: c.auto_connect,
            close_to_tray: c.close_to_tray,
            last_remote_id: c.last_remote_id,
            unattended: c.unattended,
            has_unattended_password: !c.unattended_password_hash.is_empty(),
            hide_cursors,
            share_clipboard: c.share_clipboard,
            download_dir: state.core.download_dir().to_string_lossy().into_owned(),
            device_name: c.device_name,
            host_name: synkeus_core::config::host_name(),
        },
        snapshot: state.core.snapshot(),
        address_book: state.core.address_book(),
    }
}

#[tauri::command]
fn set_device_name(state: State<'_, AppState>, name: String) -> CmdResult {
    state.core.set_device_name(&name).map_err(err)
}

/// Modifie le carnet d'adresses ; renvoie le carnet à jour.
#[tauri::command]
fn edit_address_book(state: State<'_, AppState>, edit: BookEdit) -> CmdResult<AddressBook> {
    state.core.edit_address_book(edit).map_err(err)
}

/// Enregistre les réglages du serveur puis s'y connecte.
#[tauri::command]
fn connect_server(
    state: State<'_, AppState>,
    server_address: String,
    server_password: String,
    auto_connect: bool,
) -> CmdResult {
    synkeus_core::net::parse_address(&server_address)?;
    state
        .core
        .set_server(&server_address, &server_password, auto_connect)
        .map_err(err)?;
    state.core.connect_server();
    Ok(())
}

#[tauri::command]
fn disconnect_server(state: State<'_, AppState>) {
    state.core.disconnect_server();
}

#[tauri::command]
fn save_preferences(state: State<'_, AppState>, auto_connect: bool, close_to_tray: bool) -> CmdResult {
    state
        .core
        .update_config(|c| {
            c.auto_connect = auto_connect;
            c.close_to_tray = close_to_tray;
        })
        .map(|_| ())
        .map_err(err)
}

#[tauri::command]
fn trust_certificate(state: State<'_, AppState>, fingerprint: String) -> CmdResult {
    state.core.trust_certificate(&fingerprint).map_err(err)
}

#[tauri::command]
fn request_session(state: State<'_, AppState>, target_id: String, access_password: Option<String>) -> CmdResult {
    let id = synkeus_core::normalize_id(&target_id);
    if !(3..=12).contains(&id.len()) {
        return Err("Saisissez le numéro de l'appareil (3 à 12 chiffres).".into());
    }
    state.core.request_session(&id, access_password);
    Ok(())
}

#[tauri::command]
fn cancel_request(state: State<'_, AppState>) {
    state.core.cancel_request();
}

#[tauri::command]
fn respond(state: State<'_, AppState>, request_id: u64, accept: bool) {
    state.core.respond(request_id, accept);
}

#[tauri::command]
fn end_session(state: State<'_, AppState>) {
    state.core.end_session();
}

/// Hôte : déconnecte un seul contrôleur.
#[tauri::command]
fn end_controller(state: State<'_, AppState>, peer_id: String) {
    state.core.end_controller(&peer_id);
}

#[tauri::command]
fn send_input(state: State<'_, AppState>, msg: PeerMsg) {
    state.core.send_input(msg);
}

#[tauri::command]
fn set_unattended(state: State<'_, AppState>, enabled: bool, password: Option<String>) -> CmdResult {
    state.core.set_unattended(enabled, password.as_deref()).map_err(err)
}

/// Accès sans surveillance : montrer ou non les flèches des contrôleurs.
#[tauri::command]
fn set_hide_cursors(state: State<'_, AppState>, enabled: bool) -> CmdResult {
    state
        .core
        .update_config(|c| c.hide_cursors = Some(enabled))
        .map(|_| ())
        .map_err(err)
}

#[tauri::command]
fn send_chat(state: State<'_, AppState>, text: String) {
    state.core.send_chat(&text);
}

#[tauri::command]
fn send_files(state: State<'_, AppState>, paths: Vec<String>) {
    for p in paths {
        state.core.send_file(p.into());
    }
}

#[tauri::command]
fn cancel_transfer(state: State<'_, AppState>, id: u64, incoming: bool) {
    state.core.cancel_transfer(id, incoming);
}

#[tauri::command]
fn set_share_clipboard(state: State<'_, AppState>, enabled: bool) -> CmdResult {
    state.core.set_share_clipboard(enabled).map_err(err)
}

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

/// Formats vidéo que l'interface sait décoder (WebCodecs), annoncés à l'hôte.
#[tauri::command]
fn set_video_decoders(state: State<'_, AppState>, codecs: Vec<String>) {
    state.core.set_video_decoders(codecs);
}

/// Image H.264 illisible : demander une image clé à l'hôte.
#[tauri::command]
fn request_keyframe(state: State<'_, AppState>) {
    state.core.request_keyframe();
}

/// Autorisations de confidentialité de macOS ; `None` ailleurs.
#[tauri::command]
fn get_permissions() -> Option<synkeus_system::Permissions> {
    synkeus_system::permissions(false)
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
async fn install_system_service(state: State<'_, AppState>, hide_cursors: bool) -> CmdResult<ServiceState> {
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
    let setup = serde_json::to_vec(&agent::setup_for_machine(&cfg, hide_cursors)).map_err(err)?;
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
    let exe = synkeus_system::current_exe().map_err(err)?;
    let args = vec![
        agent::CURSORS_ARG.to_string(),
        if hide { "hide" } else { "show" }.to_string(),
    ];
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

/// L'interface s'abonne aux images de l'écran distant (données binaires brutes).
#[tauri::command]
fn subscribe_frames(state: State<'_, AppState>, channel: Channel<InvokeResponseBody>) {
    *state.frames.lock().unwrap_or_else(|e| e.into_inner()) = Some(channel);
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
            get_state,
            connect_server,
            disconnect_server,
            save_preferences,
            trust_certificate,
            request_session,
            cancel_request,
            respond,
            end_session,
            end_controller,
            send_input,
            set_unattended,
            set_hide_cursors,
            set_system_service_cursors,
            subscribe_frames,
            send_chat,
            send_files,
            cancel_transfer,
            set_share_clipboard,
            open_download_dir,
            reveal_file,
            pick_files,
            set_video_decoders,
            request_keyframe,
            get_service_state,
            set_session_service,
            install_system_service,
            uninstall_system_service,
            set_device_name,
            edit_address_book,
            get_permissions,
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
