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
//! * [`cursor`] : position et forme du curseur, montrées au contrôleur.
//!
//! Ce crate ne dépend d'aucune bibliothèque C : il se vérifie pour toutes les
//! plateformes depuis n'importe laquelle (`cargo check --target …`).

pub mod cursor;
pub mod machine;
pub mod marker;
pub mod session;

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
