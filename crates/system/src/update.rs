//! Remplacement de l'application par une nouvelle version, sans la
//! désinstaller : réglages, numéro et service système restent en place.
//!
//! [`install`] tourne avec les droits qu'il faut pour remplacer l'application
//! (ceux d'un administrateur, sauf pour une AppImage et le plus souvent sous
//! macOS). Il crée un dossier que lui seul peut modifier, y fait déposer le
//! paquet vérifié par l'appelant, puis l'installe : aucun autre programme ne
//! peut échanger le paquet entre la vérification et l'installation.

use std::path::{Path, PathBuf};

use anyhow::Result;

pub use imp::{format, install};

/// Dépose le paquet vérifié dans le dossier donné ; renvoie son chemin.
pub type Stage<'a> = &'a dyn Fn(&Path) -> Result<PathBuf>;

// ------------------------------------------------------------------ Linux

#[cfg(target_os = "linux")]
mod imp {
    use std::fs;
    use std::os::unix::fs::DirBuilderExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use anyhow::{Context, Result, bail};

    use super::Stage;

    /// Seul root y accède.
    const DIR: &str = "/var/cache/synkeus-maj";
    const LOCK: &str = "/run/synkeus-maj.lock";

    fn succeeds(program: &str, args: &[&str]) -> bool {
        Command::new(program)
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// Type du paquet installé ; `None` si l'application a été compilée ou
    /// copiée à la main.
    pub fn format() -> Option<&'static str> {
        if std::env::var_os("APPIMAGE").is_some() {
            return Some("appimage");
        }
        let exe = std::env::current_exe().ok()?;
        // Un paquet remplacé pendant que ce programme tourne.
        let exe = exe.to_string_lossy().trim_end_matches(" (deleted)").to_string();
        if succeeds("dpkg-query", &["-S", &exe]) {
            Some("deb")
        } else if succeeds("rpm", &["-qf", &exe]) {
            Some("rpm")
        } else {
            None
        }
    }

    pub fn install(stage: Stage) -> Result<()> {
        match format() {
            Some("appimage") => {
                let current = PathBuf::from(std::env::var_os("APPIMAGE").context("AppImage introuvable")?);
                replace_appimage(&fs::canonicalize(current)?, stage)
            }
            Some(format) => install_package(format, stage),
            None => bail!("SynKeus n'a pas été installé par un paquet"),
        }
    }

    fn install_package(format: &str, stage: Stage) -> Result<()> {
        let lock = fs::File::create(LOCK).context("droits d'administration nécessaires")?;
        if lock.try_lock().is_err() {
            bail!("une mise à jour est déjà en cours");
        }
        let dir = Path::new(DIR);
        let _ = fs::remove_dir_all(dir);
        fs::DirBuilder::new().mode(0o700).create(dir)?;
        let result = stage(dir).and_then(|package| run_installer(format, &package));
        let _ = fs::remove_dir_all(dir);
        result?;
        // En dernier : lancé par le service, ce programme peut s'arrêter avec lui.
        if crate::machine::status().installed && !succeeds("systemctl", &["restart", "synkeus.service"]) {
            tracing::warn!("le service système n'a pas redémarré");
        }
        Ok(())
    }

    fn run_installer(format: &str, package: &Path) -> Result<()> {
        // Le gestionnaire de paquets de la distribution, pour les dépendances ;
        // à défaut, l'outil de base.
        let tools: &[(&str, &[&str])] = match format {
            "deb" => &[
                (
                    "apt-get",
                    &[
                        "install",
                        "-y",
                        "--no-install-recommends",
                        "-o",
                        "DPkg::Lock::Timeout=60",
                        "-o",
                        "APT::Sandbox::User=root",
                    ],
                ),
                ("dpkg", &["-i"]),
            ],
            _ => &[
                ("dnf", &["install", "-y"]),
                ("zypper", &["--non-interactive", "install", "--allow-unsigned-rpm"]),
                ("rpm", &["-U"]),
            ],
        };
        for (program, args) in tools {
            let run = Command::new(program)
                .args(*args)
                .arg(package)
                .env("DEBIAN_FRONTEND", "noninteractive")
                .status();
            match run {
                Ok(status) if status.success() => return Ok(()),
                Ok(status) => bail!("{program} a échoué ({status})"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("lancement de {program}")),
            }
        }
        bail!("aucun outil pour installer un paquet {format}")
    }

    /// Remplace le fichier d'un coup : à aucun moment il n'est incomplet.
    fn replace_appimage(current: &Path, stage: Stage) -> Result<()> {
        let dir = current
            .parent()
            .context("dossier de l'AppImage")?
            .join(format!(".synkeus-maj-{}", std::process::id()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .context("le dossier de l'AppImage n'est pas modifiable")?;
        let replace = || -> Result<()> {
            let new = stage(&dir)?;
            fs::set_permissions(&new, fs::metadata(current)?.permissions())?;
            fs::rename(&new, current)?;
            Ok(())
        };
        let result = replace();
        let _ = fs::remove_dir_all(&dir);
        result
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        #[test]
        fn appimage_is_replaced_in_place() {
            let dir = std::env::temp_dir().join(format!("synkeus-appimage-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            let app = dir.join("Synkeus.AppImage");
            fs::write(&app, "ancienne").unwrap();
            fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();

            // Paquet refusé : l'application reste comme elle était.
            assert!(replace_appimage(&app, &|_| bail!("signature refusée")).is_err());
            assert_eq!(fs::read_to_string(&app).unwrap(), "ancienne");

            replace_appimage(&app, &|dir| {
                let new = dir.join("nouvelle.AppImage");
                fs::write(&new, "nouvelle")?;
                Ok(new)
            })
            .unwrap();
            assert_eq!(fs::read_to_string(&app).unwrap(), "nouvelle");
            assert_eq!(fs::metadata(&app).unwrap().permissions().mode() & 0o777, 0o755);
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "rien ne traîne");
            fs::remove_dir_all(dir).unwrap();
        }
    }
}

// ------------------------------------------------------------------ macOS

#[cfg(target_os = "macos")]
mod imp {
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use anyhow::{Context, Result, bail};

    use super::Stage;

    /// `…/Synkeus.app`, si l'application est installée (ni ouverte depuis
    /// l'image disque, ni déplacée à l'abri par macOS).
    fn bundle() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let app = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"))?;
        let path = app.to_string_lossy();
        (!path.starts_with("/Volumes/") && !path.contains("/AppTranslocation/")).then(|| app.to_path_buf())
    }

    pub fn format() -> Option<&'static str> {
        bundle().map(|_| "dmg")
    }

    fn run(program: &str, args: &[&str]) -> Result<()> {
        run_with(program, args, "")
    }

    fn run_with(program: &str, args: &[&str], input: &str) -> Result<()> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        // Un programme qui n'attend rien peut avoir déjà fermé son entrée.
        let _ = child.stdin.take().context("entrée")?.write_all(input.as_bytes());
        let out = child.wait_with_output()?;
        if !out.status.success() {
            bail!("{program} : {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }

    pub fn install(stage: Stage) -> Result<()> {
        let app = bundle().context("SynKeus n'est pas dans le dossier Applications")?;
        let dir = app.parent().context("dossier de l'application")?.join(".synkeus-maj");
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let result = stage(&dir).and_then(|image| replace(&app, &image, &dir));
        let _ = fs::remove_dir_all(&dir);
        result
    }

    fn replace(app: &Path, image: &Path, dir: &Path) -> Result<()> {
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let volume = dir.join("volume");
        let new = dir.join("nouvelle.app");
        fs::create_dir(&volume)?;
        // L'image demande d'accepter la licence, déjà acceptée à la première
        // installation.
        run_with(
            "/usr/bin/hdiutil",
            &[
                "attach",
                "-nobrowse",
                "-readonly",
                "-noautoopen",
                "-mountpoint",
                &text(&volume),
                &text(image),
            ],
            "Y\n",
        )?;
        let copied = run("/usr/bin/ditto", &[&text(&volume.join("Synkeus.app")), &text(&new)]);
        // Toujours refermée : le dossier ne pourrait pas être supprimé.
        run("/usr/bin/hdiutil", &["detach", "-force", &text(&volume)])?;
        copied?;
        // Même propriétaire qu'avant, y compris avec les droits d'administration.
        let owner = fs::metadata(app)?;
        run(
            "/usr/sbin/chown",
            &["-R", &format!("{}:{}", owner.uid(), owner.gid()), &text(&new)],
        )?;
        let old = dir.join("ancienne.app");
        fs::rename(app, &old)?;
        if let Err(e) = fs::rename(&new, app) {
            fs::rename(&old, app)?;
            return Err(e.into());
        }
        Ok(())
    }

    /// Les autorisations de macOS sont liées à une version précise d'une
    /// application sans signature d'éditeur : cochées, mais sans effet. On les
    /// retire, pour que macOS les redemande.
    pub fn forget_permissions() {
        for service in ["ScreenCapture", "Accessibility"] {
            if let Err(e) = run("/usr/bin/tccutil", &["reset", service, "org.synkeus.client"]) {
                tracing::debug!("autorisation {service} : {e:#}");
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use imp::forget_permissions;

// ------------------------------------------------------------------ Windows

/// Windows ne remplace pas un programme en cours d'exécution : tout SynKeus
/// doit s'arrêter avant l'installateur. Une copie de l'exécutable,
/// `<installation>\maj\synkeus-maj.exe`, fait donc le travail à sa place :
///
/// 1. [`install`] (administrateur) y dépose le paquet, signale la mise à jour
///    par un fichier témoin, lance la copie avec [`RUN_ARG`] et rend la main ;
/// 2. chaque application ouverte voit le témoin ([`pending`]), lance la copie
///    avec [`FINISH_ARG`] et se ferme ;
/// 3. la copie privilégiée lance l'installateur et note le résultat ;
/// 4. les autres, sans droits particuliers, l'attendent pour rouvrir
///    l'application.
#[cfg(windows)]
mod imp {
    use std::fs;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};

    use anyhow::{Context, Result, bail};

    use super::{FAILED_ARG, RUN_ARG, Stage};

    const HELPER: &str = "synkeus-maj.exe";
    const MARKER: &str = "en-cours";
    const RESULT: &str = "resultat.txt";
    const LOG: &str = "installation.log";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    /// Temps laissé aux applications ouvertes pour se fermer.
    const LEAVE: Duration = Duration::from_secs(8);
    /// Un témoin plus ancien vient d'une mise à jour interrompue.
    const MARKER_AGE: Duration = Duration::from_secs(120);
    /// Attente maximale de l'installateur.
    const MAX_WAIT: Duration = Duration::from_secs(15 * 60);

    fn install_dir() -> Result<PathBuf> {
        let exe = std::env::current_exe()?;
        Ok(exe.parent().context("dossier d'installation")?.to_path_buf())
    }

    pub fn format() -> Option<&'static str> {
        let exe = std::env::current_exe().ok()?;
        crate::machine::check_executable(&exe).ok()?;
        Some(if crate::windows::installed_by_msi() {
            "msi"
        } else {
            "exe"
        })
    }

    pub fn install(stage: Stage) -> Result<()> {
        if format().is_none() {
            bail!("SynKeus n'a pas été installé par son installateur");
        }
        let dir = install_dir()?.join("maj");
        // Impossible à supprimer tant qu'il tourne.
        if dir.join(HELPER).exists() && fs::remove_file(dir.join(HELPER)).is_err() {
            bail!("une mise à jour est déjà en cours");
        }
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).context("droits d'administration nécessaires")?;
        let start = || -> Result<()> {
            let package = stage(&dir)?;
            let helper = dir.join(HELPER);
            fs::copy(std::env::current_exe()?, &helper)?;
            fs::write(dir.join(MARKER), b"")?;
            Command::new(&helper)
                .arg(RUN_ARG)
                .arg(&package)
                .current_dir(std::env::temp_dir())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()?;
            Ok(())
        };
        start().inspect_err(|_| drop(fs::remove_dir_all(&dir)))
    }

    /// Une mise à jour attend-elle que cette application se ferme ?
    pub fn pending() -> bool {
        let fresh = || -> Option<bool> {
            let marker = fs::metadata(install_dir().ok()?.join("maj").join(MARKER)).ok()?;
            Some(marker.modified().ok()?.elapsed().unwrap_or_default() < MARKER_AGE)
        };
        fresh().unwrap_or(false)
    }

    /// Lance le programme qui rouvrira l'application après l'installation.
    pub fn reopen_later(args: &[&str]) -> Result<()> {
        Command::new(install_dir()?.join("maj").join(HELPER))
            .arg(super::FINISH_ARG)
            .args(args)
            .current_dir(std::env::temp_dir())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        Ok(())
    }

    fn system(program: &str) -> PathBuf {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        PathBuf::from(root).join("System32").join(program)
    }

    /// Dans la copie privilégiée.
    pub fn run(package: &Path) -> Result<()> {
        std::thread::sleep(LEAVE);
        let dir = install_dir()?;
        let msi = package.extension().is_some_and(|e| e.eq_ignore_ascii_case("msi"));
        let mut command = if msi {
            let mut c = Command::new(system("msiexec.exe"));
            c.arg("/i")
                .arg(package)
                .args(["/qn", "/norestart", "/l*v"])
                .arg(dir.join(LOG));
            c
        } else {
            let mut c = Command::new(package);
            c.args(["/S", "/UPDATE"]);
            c
        };
        let result = match command.creation_flags(CREATE_NO_WINDOW).status() {
            // 1641 et 3010 : installé, un redémarrage de Windows est conseillé.
            Ok(s) if matches!(s.code(), Some(0 | 1641 | 3010)) => Ok(()),
            Ok(s) => Err(format!("l'installateur a échoué ({s})")),
            Err(e) => Err(format!("installateur : {e}")),
        };
        if result.is_err() {
            // L'installateur l'avait peut-être arrêté.
            let _ = Command::new(system("sc.exe"))
                .args(["start", "Synkeus"])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }
        let _ = fs::remove_file(package);
        let _ = fs::remove_file(dir.join(MARKER));
        fs::write(dir.join(RESULT), result.as_ref().err().map_or("ok", String::as_str))?;
        // Ce programme ne peut pas se supprimer lui-même : Windows s'en
        // chargera au prochain démarrage (ou la prochaine mise à jour).
        for name in [HELPER, RESULT, LOG] {
            crate::windows::delete_at_reboot(&dir.join(name));
        }
        crate::windows::delete_at_reboot(&dir);
        result.map_err(anyhow::Error::msg)
    }

    /// Dans la copie sans droits : attend la fin, puis rouvre l'application.
    pub fn finish(args: &[String]) -> Result<()> {
        let dir = install_dir()?;
        let start = Instant::now();
        let result = loop {
            if let Ok(text) = fs::read_to_string(dir.join(RESULT)) {
                break text;
            }
            if start.elapsed() > MAX_WAIT {
                break "l'installateur ne répond pas".into();
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        let app = dir.parent().context("dossier d'installation")?;
        let mut command = Command::new(app.join("synkeus.exe"));
        command.args(args).current_dir(app);
        if result != "ok" {
            command.arg(FAILED_ARG);
        }
        command.spawn()?;
        Ok(())
    }
}

#[cfg(windows)]
pub use imp::{finish, pending, reopen_later, run};

/// Windows : la copie privilégiée lance l'installateur donné en argument.
pub const RUN_ARG: &str = "--run-update";
/// Windows : la copie sans droits attend, puis rouvre l'application.
pub const FINISH_ARG: &str = "--finish-update";
/// L'application est rouverte après une mise à jour qui a échoué.
pub const FAILED_ARG: &str = "--update-failed";

/// Une session est ouverte dans l'application : le service système ne doit
/// pas installer de mise à jour. Seul Windows ferme l'application pour cela.
pub fn hold(session: bool) {
    #[cfg(windows)]
    crate::windows::hold_updates(session);
    #[cfg(not(windows))]
    let _ = session;
}

/// Une application de cet ordinateur est-elle en session ?
pub fn held() -> bool {
    #[cfg(windows)]
    return crate::windows::updates_held();
    #[cfg(not(windows))]
    false
}

// ------------------------------------------------------------------ Android

#[cfg(target_os = "android")]
mod imp {
    use anyhow::Result;

    use super::Stage;

    pub fn format() -> Option<&'static str> {
        Some("apk")
    }

    /// Android demande sa confirmation, puis remplace l'application : le
    /// paquet doit rester en place après le retour de cette fonction.
    pub fn install(stage: Stage) -> Result<()> {
        let dir = crate::android::update_dir().ok_or_else(|| anyhow::anyhow!("application pas encore prête"))?;
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let package = stage(&dir)?;
        crate::android::install_package(&package.to_string_lossy()).map_err(anyhow::Error::msg)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "android", windows)))]
mod imp {
    use anyhow::{Result, bail};

    use super::Stage;

    pub fn format() -> Option<&'static str> {
        None
    }

    pub fn install(_stage: Stage) -> Result<()> {
        bail!("mise à jour non prise en charge sur ce système")
    }
}
