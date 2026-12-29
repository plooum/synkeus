//! Pont avec Android. L'écran (`MediaProjection`), les gestes et le clavier
//! (service d'accessibilité), le presse-papier et les fichiers ne s'atteignent
//! que depuis Java : la classe `Bridge` de l'application s'en charge. Elle
//! appelle [`init`] au lancement, puis [`push_frame`] à chaque image.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use jni::objects::{GlobalRef, JClass, JObjectArray, JString, JValue};
use jni::{JNIEnv, JavaVM};

type Result<T = ()> = std::result::Result<T, String>;

struct Bridge {
    vm: JavaVM,
    class: GlobalRef,
    downloads: PathBuf,
    device: String,
}

static BRIDGE: OnceLock<Bridge> = OnceLock::new();
static FRAME: Mutex<Option<Frame>> = Mutex::new(None);

/// Dernière image de l'écran, éventuellement réduite.
#[derive(Clone)]
pub struct Frame {
    /// RVBA, sans espace entre les lignes.
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Taille réelle de l'écran, celle des gestes.
    pub screen: (u32, u32),
}

/// `downloads` : dossier où recevoir les fichiers ; `device` : nom du téléphone.
pub fn init(env: &mut JNIEnv, class: &JClass, downloads: PathBuf, device: String) -> Result {
    let vm = env.get_java_vm().map_err(|e| e.to_string())?;
    let class = env.new_global_ref(class).map_err(|e| e.to_string())?;
    // Relancée avec l'activité : la première référence reste bonne.
    let _ = BRIDGE.set(Bridge {
        vm,
        class,
        downloads,
        device,
    });
    Ok(())
}

pub fn download_dir() -> Option<PathBuf> {
    BRIDGE.get().map(|b| b.downloads.clone())
}

pub fn device_name() -> Option<String> {
    BRIDGE.get().map(|b| b.device.clone())
}

/// Range une image capturée ; `stride` : octets d'une ligne, marge comprise.
pub fn push_frame(data: &[u8], width: u32, height: u32, stride: usize, screen: (u32, u32)) {
    let line = width as usize * 4;
    if line == 0 || height == 0 || stride < line || data.len() < stride * (height as usize - 1) + line {
        return;
    }
    let mut pixels = Vec::with_capacity(line * height as usize);
    for row in data.chunks(stride).take(height as usize) {
        pixels.extend_from_slice(&row[..line]);
    }
    *FRAME.lock().unwrap_or_else(|e| e.into_inner()) = Some(Frame {
        pixels,
        width,
        height,
        screen,
    });
}

/// L'écran n'est plus partagé.
pub fn clear_frame() {
    *FRAME.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn frame() -> Option<Frame> {
    FRAME.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Taille de l'écran partagé ; `None` tant qu'il ne l'est pas.
pub fn screen() -> Option<(u32, u32)> {
    FRAME
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|f| f.screen)
}

fn with_env<T>(f: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T>) -> Result<T> {
    let bridge = BRIDGE.get().ok_or("application Android pas encore prête")?;
    let mut env = bridge.vm.attach_current_thread().map_err(|e| e.to_string())?;
    let class: &JClass = bridge.class.as_obj().into();
    // Les fils de Rust ne rendent jamais la main à Java : sans ce cadre, les
    // références locales s'accumuleraient.
    let result = env.with_local_frame(16, |env| f(env, class));
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
    result.map_err(|e| e.to_string())
}

fn run(name: &str, sig: &str, args: &[JValue]) -> Result {
    with_env(|env, class| env.call_static_method(class, name, sig, args).map(|_| ()))
}

fn ask(name: &str) -> Result<bool> {
    with_env(|env, class| env.call_static_method(class, name, "()Z", &[])?.z())
}

fn run_text(name: &str, text: &str) -> Result {
    with_env(|env, class| {
        let text = env.new_string(text)?;
        env.call_static_method(class, name, "(Ljava/lang/String;)V", &[JValue::Object(&text)])
            .map(|_| ())
    })
}

/// L'écran est-il partagé ?
pub fn sharing() -> bool {
    ask("sharing").unwrap_or(false)
}

/// Android demande à la personne si elle veut partager son écran. `keep` : le
/// partage reste actif entre les sessions ; sinon il s'arrête avec la session.
pub fn share_screen(keep: bool) -> Result {
    run("shareScreen", "(Z)V", &[JValue::Bool(keep.into())])
}

/// Fin de session : arrête le partage qu'elle avait demandé.
pub fn session_over() {
    if let Err(e) = run("sessionOver", "()V", &[]) {
        tracing::debug!("fin du partage : {e}");
    }
}

/// Le service d'accessibilité, qui fait les gestes, est-il activé ?
pub fn control_enabled() -> bool {
    ask("controlEnabled").unwrap_or(false)
}

/// Ouvre la page des réglages d'Android où activer ce service.
pub fn open_control_settings() -> Result {
    run("openControlSettings", "()V", &[])
}

/// Doigt sur l'écran : posé (0), déplacé (1), levé (2).
pub fn touch(step: i32, x: i32, y: i32) -> Result {
    run("touch", "(III)V", &[step.into(), x.into(), y.into()])
}

/// Molette au-dessus d'un point : `dy` crans vers le bas, `dx` vers la droite.
pub fn scroll(x: i32, y: i32, dx: i32, dy: i32) -> Result {
    run("scroll", "(IIII)V", &[x.into(), y.into(), dx.into(), dy.into()])
}

/// Bouton du système : `AccessibilityService.GLOBAL_ACTION_…`.
pub fn system_button(action: i32) -> Result {
    run("systemButton", "(I)V", &[action.into()])
}

pub fn write_text(text: &str) -> Result {
    run_text("writeText", text)
}

/// Touche (`KeyEvent.KEYCODE_…`) et modificateurs (`KeyEvent.META_…`).
pub fn press_key(code: i32, meta: i32) -> Result {
    run("pressKey", "(II)V", &[code.into(), meta.into()])
}

pub fn clipboard() -> Option<String> {
    with_env(|env, class| {
        let text = env
            .call_static_method(class, "clipboard", "()Ljava/lang/String;", &[])?
            .l()?;
        if text.is_null() {
            return Ok(None);
        }
        let text = JString::from(text);
        let text: String = env.get_string(&text)?.into();
        Ok(Some(text))
    })
    .ok()
    .flatten()
}

pub fn set_clipboard(text: &str) -> Result {
    run_text("setClipboard", text)
}

/// Garde l'écran allumé, sans les barres du système, pendant un contrôle.
pub fn immersive(on: bool) -> Result {
    run("immersive", "(Z)V", &[JValue::Bool(on.into())])
}

/// Une demande attend une réponse : notification si l'application est cachée.
pub fn notify(text: &str) -> Result {
    run_text("notify", text)
}

/// Ouvre le sélecteur de fichiers ; la réponse arrive par [`files_picked`].
pub fn pick_files() -> Result {
    run("pickFiles", "()V", &[])
}

/// Chemins des copies que l'application a faites des fichiers choisis.
pub fn files_picked(env: &mut JNIEnv, paths: &JObjectArray) -> Vec<String> {
    let count = env.get_array_length(paths).unwrap_or(0);
    (0..count)
        .filter_map(|i| {
            let path = JString::from(env.get_object_array_element(paths, i).ok()?);
            env.get_string(&path).ok().map(String::from)
        })
        .collect()
}

/// Range un fichier reçu dans les téléchargements du téléphone.
pub fn publish_file(path: &str) -> Result {
    run_text("publishFile", path)
}

pub fn open_downloads() -> Result {
    run("openDownloads", "()V", &[])
}

/// Dossier des mises à jour, que l'installateur d'Android peut lire.
pub fn update_dir() -> Option<PathBuf> {
    BRIDGE.get().map(|b| b.downloads.with_file_name("maj"))
}

/// Fait installer un paquet par Android, qui demande confirmation.
pub fn install_package(path: &str) -> Result {
    run_text("installPackage", path)
}
