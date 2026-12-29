//! Intégration de Synkeus au système d'exploitation.
//!
//! * [`session`] : « service de session », démarrage automatique et caché de
//!   l'application à l'ouverture de la session de l'utilisateur (sans droits
//!   d'administration).
//! * [`machine`] : « service système », installé par un administrateur. Un
//!   superviseur démarre avec la machine et lance, dans la session graphique
//!   active (écran de connexion compris), un agent sans fenêtre qui n'accepte
//!   que l'accès sans surveillance.
//!
//! * [`update`] : remplacement de l'application par une nouvelle version.
//! * [`input`] : souris et clavier simulés (Windows, macOS, Android).
//! * [`marker`] : flèches des contrôleurs sur l'écran de l'hôte.
//! * [`cursor`] : position et forme du curseur, montrées au contrôleur.
//!
//! Ce crate ne dépend d'aucune bibliothèque C : il se vérifie pour toutes les
//! plateformes depuis n'importe laquelle (`cargo check --target …`).

#[cfg(target_os = "android")]
pub mod android;
// Android n'a ni curseur, ni service système.
#[cfg_attr(target_os = "android", allow(dead_code))]
pub mod cursor;
#[cfg(any(windows, target_os = "macos", target_os = "android"))]
pub mod input;
#[cfg_attr(target_os = "android", allow(dead_code))]
pub mod machine;
pub mod marker;
pub mod session;
pub mod update;

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(windows)]
mod windows;

use std::path::PathBuf;

/// Chemin de l'exécutable à inscrire au démarrage. Dans une AppImage,
/// l'exécutable courant est dans un montage temporaire : on prend le fichier
/// AppImage lui-même.
pub fn current_exe() -> std::io::Result<PathBuf> {
    if cfg!(target_os = "linux")
        && let Some(appimage) = std::env::var_os("APPIMAGE")
    {
        return Ok(PathBuf::from(appimage));
    }
    std::env::current_exe()
}

/// Sous Windows, rattache le fil d'exécution au bureau qui reçoit les
/// entrées (bureau normal, écran de connexion, invite UAC), pour que la
/// capture et l'injection suivent l'utilisateur. Sans effet ailleurs.
pub fn follow_input_desktop() {
    #[cfg(windows)]
    windows::follow_input_desktop();
}

/// À appeler au tout début du programme. Windows : coordonnées en pixels
/// réels, même quand l'affichage est agrandi. Sans effet ailleurs.
pub fn init_process() {
    #[cfg(windows)]
    windows::process_dpi_aware();
}

/// Programme sans fenêtre : exécute `work` et renvoie son code de sortie. Sous
/// macOS, le fil principal traite pendant ce temps les événements du système
/// (flèches et curseur en dépendent), et `work` tourne dans un autre fil.
pub fn run_headless(work: impl FnOnce() -> i32 + Send + 'static) -> i32 {
    #[cfg(target_os = "macos")]
    return macos::run_with_main_loop(work);
    #[cfg(not(target_os = "macos"))]
    work()
}

/// Empêche macOS de mettre l'application en sommeil quand sa fenêtre est
/// cachée. Sans effet ailleurs.
pub fn stay_responsive() {
    #[cfg(target_os = "macos")]
    macos::stay_responsive();
}

/// Windows : fait simuler Ctrl+Alt+Suppr par le service système. `None`
/// ailleurs, où la combinaison n'a rien de particulier.
pub fn secure_attention() -> Option<Result<(), String>> {
    #[cfg(windows)]
    return Some(windows::request_secure_attention().map_err(|e| format!("{e:#}")));
    #[cfg(not(windows))]
    None
}

/// La session de ce processus est-elle affichée à l'écran ? Sous macOS,
/// plusieurs utilisateurs peuvent avoir leur session ouverte, chacune avec
/// son agent ; ailleurs, le superviseur s'en occupe.
pub fn session_on_console() -> bool {
    #[cfg(target_os = "macos")]
    return macos::session_on_console();
    #[cfg(not(target_os = "macos"))]
    true
}

/// Autorisations nécessaires pour être contrôlé, sous macOS et Android.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Permissions {
    /// « Enregistrement de l'écran » ; Android : l'écran est partagé.
    pub screen: bool,
    /// « Accessibilité » : souris et clavier, ou gestes.
    pub input: bool,
}

/// État des autorisations ; `None` sur les systèmes qui n'en demandent pas.
/// `ask` : demander celles qui manquent (le système affiche ses propres
/// fenêtres ; Android, seulement celle du partage de l'écran).
pub fn permissions(ask: bool) -> Option<Permissions> {
    #[cfg(target_os = "macos")]
    return Some(Permissions {
        screen: macos::screen_allowed(ask),
        input: macos::input_allowed(ask),
    });
    #[cfg(target_os = "android")]
    {
        let screen = android::sharing();
        if ask
            && !screen
            && let Err(e) = android::share_screen(false)
        {
            tracing::warn!("partage de l'écran : {e}");
        }
        Some(Permissions {
            screen,
            input: android::control_enabled(),
        })
    }
    #[cfg(not(any(target_os = "macos", target_os = "android")))]
    {
        let _ = ask;
        None
    }
}

/// Protège une valeur pour la ligne de commande d'un `ExecStart` systemd ou
/// d'un fichier `.desktop` : entre guillemets, avec `\` et `"` échappés.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn quote_exec(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for c in arg.chars() {
        if matches!(c, '"' | '\\' | '`' | '$') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// Échappe un texte pour un fichier XML (plist).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Liste de propriétés launchd (macOS) qui lance `args`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn launchd_plist(label: &str, args: &[String], extra: &str) -> String {
    let args: String = args
        .iter()
        .map(|a| format!("        <string>{}</string>\n", xml_escape(a)))
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{label}</string>
    <key>ProgramArguments</key>
    <array>
{args}    </array>
    <key>RunAtLoad</key>
    <true/>
{extra}</dict>
</plist>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(quote_exec("/opt/Synkeus 2/synkeus"), r#""/opt/Synkeus 2/synkeus""#);
        assert_eq!(quote_exec(r#"a"b\c$d"#), r#""a\"b\\c\$d""#);
        assert_eq!(xml_escape("a<b&\"c\""), "a&lt;b&amp;&quot;c&quot;");
        let plist = launchd_plist("org.synkeus.test", &["/A B/synkeus".into(), "--hidden".into()], "");
        assert!(plist.contains("<string>/A B/synkeus</string>"));
        assert!(plist.contains("<string>--hidden</string>"));
    }
}
