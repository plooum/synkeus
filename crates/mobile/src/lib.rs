//! Application Synkeus pour Android : la même interface que sur un ordinateur
//! (`crates/client/ui`), au-dessus de `synkeus-core`. Ce qui n'existe qu'en
//! Java est dans `gen/android/app/src/main/java/org/synkeus/client`.

#![cfg(target_os = "android")]

#[path = "../../client/src/commands.rs"]
mod commands;

use std::sync::{Arc, Mutex};

use jni::JNIEnv;
use jni::objects::{JByteBuffer, JClass, JObjectArray, JString};
use jni::sys::jint;
use synkeus_core::{Core, Event};
use synkeus_proto::Role;
use synkeus_system::android;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

use commands::{AppState, CmdResult, err};

/// Attend les fichiers choisis dans le sélecteur d'Android.
static PICKED: Mutex<Option<tokio::sync::oneshot::Sender<Vec<String>>>> = Mutex::new(None);

#[tauri::command]
async fn pick_files() -> CmdResult<Vec<String>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    android::pick_files()?;
    // Un second sélecteur a remplacé celui-ci : rien de choisi.
    Ok(rx.await.unwrap_or_default())
}

#[tauri::command]
fn open_download_dir() -> CmdResult {
    android::open_downloads()
}

/// Les fichiers reçus sont tous dans les téléchargements du téléphone.
#[tauri::command]
fn reveal_file(path: String) -> CmdResult {
    let _ = path;
    android::open_downloads()
}

/// Partage de l'écran (`screen`), ou service qui fait les gestes (`input`).
#[tauri::command]
fn ask_permission(which: &str) -> CmdResult {
    match which {
        "screen" => android::share_screen(true),
        _ => android::open_control_settings(),
    }
}

/// Télécharge la nouvelle version, puis la confie à l'installateur d'Android,
/// qui demande confirmation et ferme l'application.
#[tauri::command]
async fn install_update(app: AppHandle, state: State<'_, AppState>) -> CmdResult {
    let dir = app.path().app_cache_dir().map_err(err)?.join("telechargement");
    commands::download_update(&app, &state, &dir).await?;
    let result = synkeus_system::update::install(&|to| {
        let current = synkeus_core::update::CURRENT;
        Ok(synkeus_update::take(&dir, to, "apk", current)?.1)
    });
    let _ = std::fs::remove_dir_all(&dir);
    result.map_err(|e| format!("Mise à jour : {e:#}."))
}

fn on_core_event(app: &AppHandle, event: &Event) {
    let done = match event {
        Event::IncomingRequest { .. } => android::notify("Une personne demande à prendre la main sur ce téléphone."),
        Event::ChatMessage { from_me: false, .. } => android::notify("Nouveau message reçu."),
        Event::SessionStarted { role: Role::Viewer, .. } => android::immersive(true),
        Event::SessionEnded { .. } => android::immersive(false),
        Event::TransferDone {
            incoming: true, path, ..
        } => android::publish_file(path),
        _ => Ok(()),
    };
    if let Err(e) = done {
        tracing::warn!("{e}");
    }
    let _ = app.emit("synkeus", event);
}

#[tauri::mobile_entry_point]
fn run() {
    tauri::Builder::default()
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
            commands::subscribe_frames,
            commands::send_chat,
            commands::send_files,
            commands::cancel_transfer,
            commands::set_share_clipboard,
            commands::set_video_decoders,
            commands::request_keyframe,
            commands::set_device_name,
            commands::edit_address_book,
            commands::get_permissions,
            open_download_dir,
            reveal_file,
            pick_files,
            ask_permission,
            commands::check_update,
            install_update,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let frames: Arc<Mutex<Option<Channel<InvokeResponseBody>>>> = Arc::default();
            let frame_sink = frames.clone();
            let core = Core::start(
                app.path().app_data_dir()?,
                move |event| on_core_event(&handle, &event),
                move |frame| {
                    if let Some(ch) = frame_sink.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                        let _ = ch.send(InvokeResponseBody::Raw(frame.to_vec()));
                    }
                },
            )
            .map_err(err)?;
            let cfg = core.config();
            if cfg.auto_connect && !cfg.server_address.trim().is_empty() {
                core.connect_server();
            }
            app.manage(AppState { core, frames });
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into())).build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("erreur au lancement de SynKeus");
}

// ---------------------------------------------------------------- appels de Bridge.kt

/// Journal d'Android (`adb logcat -s SynKeus`).
struct Logcat;

impl std::io::Write for Logcat {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        #[link(name = "log")]
        unsafe extern "C" {
            fn __android_log_write(prio: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
        }
        const INFO: i32 = 4;
        let text: Vec<u8> = buf.trim_ascii_end().iter().copied().filter(|b| *b != 0).collect();
        if let Ok(text) = std::ffi::CString::new(text) {
            // SAFETY: deux chaînes terminées par un zéro, valides pendant l'appel.
            unsafe { __android_log_write(INFO, c"SynKeus".as_ptr(), text.as_ptr()) };
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn text(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(String::from).unwrap_or_default()
}

/// Au lancement de l'activité, avant tout le reste.
#[unsafe(no_mangle)]
extern "system" fn Java_org_synkeus_client_Bridge_init(
    mut env: JNIEnv,
    class: JClass,
    downloads: JString,
    device: JString,
) {
    // Déjà fait si l'activité est recréée.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new("warn,synkeus=info"))
        .with_ansi(false)
        .without_time()
        .with_writer(|| std::io::LineWriter::new(Logcat))
        .try_init();
    let (downloads, device) = (text(&mut env, &downloads), text(&mut env, &device));
    if let Err(e) = android::init(&mut env, &class, downloads.into(), device) {
        tracing::error!("pont avec Android : {e}");
    }
}

/// Une image de l'écran partagé.
#[unsafe(no_mangle)]
extern "system" fn Java_org_synkeus_client_Bridge_pushFrame(
    env: JNIEnv,
    _: JClass,
    pixels: JByteBuffer,
    width: jint,
    height: jint,
    stride: jint,
    screen_width: jint,
    screen_height: jint,
) {
    let (Ok(data), Ok(len)) = (
        env.get_direct_buffer_address(&pixels),
        env.get_direct_buffer_capacity(&pixels),
    ) else {
        return;
    };
    // SAFETY: mémoire du tampon direct, que Java garde ouvert pendant l'appel.
    let data = unsafe { std::slice::from_raw_parts(data, len) };
    let size = |v: jint| u32::try_from(v).unwrap_or(0);
    android::push_frame(
        data,
        size(width),
        size(height),
        size(stride) as usize,
        (size(screen_width), size(screen_height)),
    );
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_synkeus_client_Bridge_sharingStopped(_: JNIEnv, _: JClass) {
    android::clear_frame();
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_synkeus_client_Bridge_filesPicked(mut env: JNIEnv, _: JClass, paths: JObjectArray) {
    let paths = android::files_picked(&mut env, &paths);
    if let Some(tx) = PICKED.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = tx.send(paths);
    }
}
