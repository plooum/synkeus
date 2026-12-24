//! Service de session : l'application démarre, cachée dans la zone de
//! notification, à chaque ouverture de session de l'utilisateur.
//!
//! * Linux : entrée de démarrage automatique XDG
//!   (`~/.config/autostart/synkeus.desktop`), reconnue par tous les bureaux.
//! * Windows : valeur `Synkeus` de la clé `Run` de l'utilisateur.
//! * macOS : agent launchd de l'utilisateur
//!   (`~/Library/LaunchAgents/org.synkeus.client.plist`), relancé s'il s'arrête
//!   anormalement.

use std::path::Path;

use anyhow::Result;

/// Argument qui démarre l'application cachée.
pub const HIDDEN_ARG: &str = "--hidden";

/// Le service de session est-il installé ?
pub fn is_installed() -> bool {
    imp::is_installed()
}

/// Installe le service de session pour l'exécutable `exe`.
pub fn install(exe: &Path) -> Result<()> {
    imp::install(exe)
}

/// Désinstalle le service de session (sans effet s'il est absent).
pub fn uninstall() -> Result<()> {
    imp::uninstall()
}

#[cfg(target_os = "linux")]
mod imp {
    use std::path::{Path, PathBuf};

    use anyhow::{Context, Result};

    fn entry_path() -> Option<PathBuf> {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(config.join("autostart").join("synkeus.desktop"))
    }

    pub fn is_installed() -> bool {
        entry_path().is_some_and(|p| p.exists())
    }

    pub fn install(exe: &Path) -> Result<()> {
        let path = entry_path().context("dossier personnel introuvable")?;
        std::fs::create_dir_all(path.parent().expect("chemin complet"))?;
        let entry = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=SynKeus\n\
             Comment=Prise en main à distance (démarrage automatique)\n\
             Exec={} {}\n\
             Terminal=false\n\
             NoDisplay=true\n\
             X-GNOME-Autostart-enabled=true\n",
            crate::quote_exec(&exe.to_string_lossy()),
            super::HIDDEN_ARG
        );
        std::fs::write(&path, entry).with_context(|| format!("écriture de {}", path.display()))
    }

    pub fn uninstall() -> Result<()> {
        match entry_path() {
            Some(p) if p.exists() => {
                std::fs::remove_file(&p).with_context(|| format!("suppression de {}", p.display()))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::{Path, PathBuf};

    use anyhow::{Context, Result};

    const LABEL: &str = "org.synkeus.client";

    fn plist_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library/LaunchAgents")
                .join(format!("{LABEL}.plist")),
        )
    }

    pub fn is_installed() -> bool {
        plist_path().is_some_and(|p| p.exists())
    }

    pub fn install(exe: &Path) -> Result<()> {
        let path = plist_path().context("dossier personnel introuvable")?;
        std::fs::create_dir_all(path.parent().expect("chemin complet"))?;
        // Relancé s'il s'arrête anormalement, mais pas après « Quitter ».
        let extra = "    <key>KeepAlive</key>\n    <dict>\n        <key>SuccessfulExit</key>\n        <false/>\n    </dict>\n    <key>ProcessType</key>\n    <string>Interactive</string>\n";
        let plist = crate::launchd_plist(
            LABEL,
            &[exe.to_string_lossy().into_owned(), super::HIDDEN_ARG.into()],
            extra,
        );
        std::fs::write(&path, plist).with_context(|| format!("écriture de {}", path.display()))
    }

    pub fn uninstall() -> Result<()> {
        match plist_path() {
            Some(p) if p.exists() => {
                std::fs::remove_file(&p).with_context(|| format!("suppression de {}", p.display()))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use anyhow::Result;

    pub fn is_installed() -> bool {
        crate::windows::run_value().is_some()
    }

    pub fn install(exe: &Path) -> Result<()> {
        let command = format!(
            "{} {}",
            crate::windows::quote_arg(&exe.to_string_lossy()),
            super::HIDDEN_ARG
        );
        crate::windows::set_run_value(Some(&command))
    }

    pub fn uninstall() -> Result<()> {
        crate::windows::set_run_value(None)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod imp {
    use std::path::Path;

    use anyhow::{Result, bail};

    pub fn is_installed() -> bool {
        false
    }

    pub fn install(_exe: &Path) -> Result<()> {
        bail!("démarrage automatique non pris en charge sur ce système")
    }

    pub fn uninstall() -> Result<()> {
        Ok(())
    }
}
