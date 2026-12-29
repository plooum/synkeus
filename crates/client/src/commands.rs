//! Commandes de l'interface communes au bureau et à Android : le crate
//! `synkeus-mobile` reprend ce fichier tel quel.

use std::sync::{Arc, Mutex};

use serde::Serialize;
use synkeus_core::{AddressBook, BookEdit, Core, Snapshot};
use synkeus_proto::PeerMsg;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, State};

pub struct AppState {
    pub core: Core,
    pub frames: Arc<Mutex<Option<Channel<InvokeResponseBody>>>>,
}

/// Réglages présentés à l'interface (sans l'empreinte du mot de passe).
#[derive(Serialize)]
pub struct UiConfig {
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
pub struct UiState {
    version: &'static str,
    /// L'application sait se mettre à jour (`false` : compilée à la main).
    updates: bool,
    config: UiConfig,
    snapshot: Snapshot,
    address_book: AddressBook,
}

pub type CmdResult<T = ()> = Result<T, String>;

pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
pub fn get_state(state: State<'_, AppState>) -> UiState {
    let c = state.core.config();
    let hide_cursors = c.hides_cursors(false);
    UiState {
        version: env!("CARGO_PKG_VERSION"),
        updates: synkeus_system::update::format().is_some(),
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
pub fn set_device_name(state: State<'_, AppState>, name: String) -> CmdResult {
    state.core.set_device_name(&name).map_err(err)
}

/// Modifie le carnet d'adresses ; renvoie le carnet à jour.
#[tauri::command]
pub fn edit_address_book(state: State<'_, AppState>, edit: BookEdit) -> CmdResult<AddressBook> {
    state.core.edit_address_book(edit).map_err(err)
}

/// Enregistre les réglages du serveur puis s'y connecte.
#[tauri::command]
pub fn connect_server(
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
pub fn disconnect_server(state: State<'_, AppState>) {
    state.core.disconnect_server();
}

#[tauri::command]
pub fn save_preferences(state: State<'_, AppState>, auto_connect: bool, close_to_tray: bool) -> CmdResult {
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
pub fn trust_certificate(state: State<'_, AppState>, fingerprint: String) -> CmdResult {
    state.core.trust_certificate(&fingerprint).map_err(err)
}

#[tauri::command]
pub fn request_session(state: State<'_, AppState>, target_id: String, access_password: Option<String>) -> CmdResult {
    let id = synkeus_core::normalize_id(&target_id);
    if !(3..=12).contains(&id.len()) {
        return Err("Saisissez le numéro de l'appareil (3 à 12 chiffres).".into());
    }
    state.core.request_session(&id, access_password);
    Ok(())
}

#[tauri::command]
pub fn cancel_request(state: State<'_, AppState>) {
    state.core.cancel_request();
}

#[tauri::command]
pub fn respond(state: State<'_, AppState>, request_id: u64, accept: bool) {
    state.core.respond(request_id, accept);
}

#[tauri::command]
pub fn end_session(state: State<'_, AppState>) {
    state.core.end_session();
}

/// Hôte : déconnecte un seul contrôleur.
#[tauri::command]
pub fn end_controller(state: State<'_, AppState>, peer_id: String) {
    state.core.end_controller(&peer_id);
}

#[tauri::command]
pub fn send_input(state: State<'_, AppState>, msg: PeerMsg) {
    state.core.send_input(msg);
}

#[tauri::command]
pub fn set_unattended(state: State<'_, AppState>, enabled: bool, password: Option<String>) -> CmdResult {
    state.core.set_unattended(enabled, password.as_deref()).map_err(err)
}

/// Accès sans surveillance : montrer ou non les flèches des contrôleurs.
#[tauri::command]
pub fn set_hide_cursors(state: State<'_, AppState>, enabled: bool) -> CmdResult {
    state
        .core
        .update_config(|c| c.hide_cursors = Some(enabled))
        .map(|_| ())
        .map_err(err)
}

#[tauri::command]
pub fn send_chat(state: State<'_, AppState>, text: String) {
    state.core.send_chat(&text);
}

#[tauri::command]
pub fn send_files(state: State<'_, AppState>, paths: Vec<String>) {
    for p in paths {
        state.core.send_file(p.into());
    }
}

#[tauri::command]
pub fn cancel_transfer(state: State<'_, AppState>, id: u64, incoming: bool) {
    state.core.cancel_transfer(id, incoming);
}

#[tauri::command]
pub fn set_share_clipboard(state: State<'_, AppState>, enabled: bool) -> CmdResult {
    state.core.set_share_clipboard(enabled).map_err(err)
}

/// Formats vidéo que l'interface sait décoder (WebCodecs), annoncés à l'hôte.
#[tauri::command]
pub fn set_video_decoders(state: State<'_, AppState>, codecs: Vec<String>) {
    state.core.set_video_decoders(codecs);
}

/// Image H.264 illisible : demander une image clé à l'hôte.
#[tauri::command]
pub fn request_keyframe(state: State<'_, AppState>) {
    state.core.request_keyframe();
}

/// Autorisations de macOS ou d'Android ; `None` ailleurs.
#[tauri::command]
pub fn get_permissions() -> Option<synkeus_system::Permissions> {
    synkeus_system::permissions(false)
}

/// L'interface s'abonne aux images de l'écran distant (données binaires brutes).
#[tauri::command]
pub fn subscribe_frames(state: State<'_, AppState>, channel: Channel<InvokeResponseBody>) {
    *state.frames.lock().unwrap_or_else(|e| e.into_inner()) = Some(channel);
}

// ---------------------------------------------------------------- mises à jour

/// Nouvelle version proposée par le serveur.
#[derive(Serialize)]
pub struct UpdateInfo {
    version: String,
    notes: String,
    size: u64,
}

async fn find_update(state: &AppState) -> CmdResult<Option<synkeus_core::update::Update>> {
    let Some(format) = synkeus_system::update::format() else {
        return Ok(None);
    };
    synkeus_core::update::find(&state.core.config(), format, synkeus_core::update::CURRENT)
        .await
        .map_err(|e| format!("Recherche de mise à jour : {e:#}."))
}

#[tauri::command]
pub async fn check_update(state: State<'_, AppState>) -> CmdResult<Option<UpdateInfo>> {
    Ok(find_update(&state).await?.map(|u| UpdateInfo {
        version: u.catalog.version,
        notes: u.catalog.notes,
        size: u.package.size,
    }))
}

/// Télécharge la nouvelle version dans `dir` ; l'interface suit la progression.
pub async fn download_update(app: &AppHandle, state: &AppState, dir: &std::path::Path) -> CmdResult {
    if state.core.snapshot().session.is_some() {
        return Err("Terminez d'abord la session en cours.".into());
    }
    let update = find_update(state).await?.ok_or("SynKeus est déjà à jour.")?;
    let progress = |percent: u8| drop(app.emit("synkeus-update", serde_json::json!({ "percent": percent })));
    synkeus_core::update::download(&state.core.config(), &update, dir, progress)
        .await
        .map_err(|e| format!("Téléchargement de la mise à jour : {e:#}."))?;
    // Une session a pu commencer entre-temps.
    if state.core.snapshot().session.is_some() {
        return Err("Une session vient de commencer : relancez la mise à jour ensuite.".into());
    }
    Ok(())
}
