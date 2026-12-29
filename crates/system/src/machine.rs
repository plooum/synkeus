//! Service système : accès sans surveillance permanent, même avant
//! l'ouverture d'une session.
//!
//! L'installation (droits d'administration) inscrit un service qui démarre
//! avec la machine :
//!
//! * Windows : service `Synkeus` (compte SYSTEM). Le superviseur lance
//!   l'agent dans la session de la console active, avec le jeton SYSTEM :
//!   l'agent voit l'écran de connexion comme le bureau de l'utilisateur.
//! * Linux : unité systemd `synkeus.service` (root). Le superviseur repère la
//!   session graphique X11 active (écran de connexion compris) et y lance
//!   l'agent. Les sessions Wayland ne permettent pas la capture.
//! * macOS : agent launchd système (`/Library/LaunchAgents`), lancé par
//!   launchd dans la fenêtre de connexion et dans les sessions ouvertes.
//!
//! L'agent est l'application elle-même, sans fenêtre (`--agent`), avec une
//! configuration propre à la machine : il a son propre numéro et n'accepte
//! que l'accès sans surveillance. Il publie son état dans `status.json`,
//! lisible par tous, que l'application affiche.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Argument de l'agent sans fenêtre.
pub const AGENT_ARG: &str = "--agent";
/// Argument du superviseur (service).
pub const SERVICE_ARG: &str = "--service";
/// Argument donnant le dossier de configuration de la machine.
pub const CONFIG_DIR_ARG: &str = "--config-dir";

const STATUS_FILE: &str = "status.json";

/// Dossier de configuration de l'agent, commun à la machine.
pub fn config_dir() -> PathBuf {
    if cfg!(windows) {
        let base = std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
        PathBuf::from(base).join("Synkeus")
    } else if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/Synkeus")
    } else {
        PathBuf::from("/var/lib/synkeus")
    }
}

/// État de l'agent, publié dans `status.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentStatus {
    /// Numéro attribué par le serveur.
    pub id: Option<String>,
    /// « connected », « connecting », « disconnected » ou « error ».
    pub status: String,
    pub message: Option<String>,
    /// Numéro du contrôleur, pendant une session.
    pub session: Option<String>,
    /// macOS : autorisations de confidentialité de l'agent.
    #[serde(default)]
    pub permissions: Option<crate::Permissions>,
    /// Les flèches des contrôleurs sont cachées (`None` : version précédente).
    #[serde(default)]
    pub hide_cursors: Option<bool>,
    /// Le service installe lui-même les mises à jour.
    #[serde(default)]
    pub auto_update: Option<bool>,
}

/// Enregistre l'état de l'agent (lisible par tous les utilisateurs).
pub fn write_status(dir: &Path, status: &AgentStatus) {
    let path = dir.join(STATUS_FILE);
    let json = serde_json::to_vec_pretty(status).expect("sérialisable");
    match std::fs::write(&path, json) {
        Err(e) => tracing::warn!("écriture de {} : {e}", path.display()),
        #[cfg(unix)]
        Ok(()) => {
            use std::os::unix::fs::PermissionsExt;
            // macOS : l'agent change d'identité (root dans la fenêtre de
            // connexion, puis l'utilisateur) et doit pouvoir le réécrire.
            let mode = if cfg!(target_os = "macos") { 0o666 } else { 0o644 };
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode));
        }
        #[cfg(not(unix))]
        Ok(()) => {}
    }
}

/// État du service système, pour l'interface.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ServiceStatus {
    pub installed: bool,
    /// Dernier état publié par l'agent.
    pub agent: Option<AgentStatus>,
}

pub fn status() -> ServiceStatus {
    let installed = imp::is_installed();
    let agent = installed
        .then(|| std::fs::read(config_dir().join(STATUS_FILE)).ok())
        .flatten()
        .and_then(|b| serde_json::from_slice(&b).ok());
    ServiceStatus { installed, agent }
}

/// Prépare le dossier de configuration de la machine (droits d'administration).
pub fn prepare_config_dir() -> Result<PathBuf> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("création de {}", dir.display()))?;
    imp::secure_config_dir(&dir)?;
    Ok(dir)
}

/// Inscrit et démarre le service (droits d'administration). La
/// configuration de la machine doit déjà être en place.
pub fn install(exe: &Path) -> Result<()> {
    check_executable(exe)?;
    imp::install(exe, &config_dir())
}

/// Vérifie que `exe` peut servir au service système. Le service tourne
/// avec les droits d'administration et lance cet exécutable : s'il était
/// modifiable depuis une session ordinaire (AppImage dans le dossier
/// personnel, programme laissé dans Téléchargements), n'importe quel
/// programme de cette session pourrait le remplacer et obtenir ces droits.
pub fn check_executable(exe: &Path) -> Result<()> {
    let exe = std::fs::canonicalize(exe).with_context(|| format!("exécutable {}", exe.display()))?;
    if protected_location(&exe)? {
        return Ok(());
    }
    let how = if cfg!(windows) {
        "avec l'installateur (.exe ou .msi), qui le place dans Program Files"
    } else if cfg!(target_os = "macos") {
        "dans le dossier Applications"
    } else {
        "avec le paquet .deb ou .rpm (l'AppImage ne convient pas)"
    };
    anyhow::bail!(
        "le service système ne peut lancer qu'un programme modifiable par les seuls administrateurs, ce qui n'est pas le cas de {}. Installez SynKeus {how}, puis recommencez depuis l'application installée",
        exe.display()
    )
}

/// Linux : l'exécutable et tous ses dossiers parents doivent appartenir à
/// root et n'être modifiables par personne d'autre.
#[cfg(all(unix, not(target_os = "macos")))]
fn protected_location(exe: &Path) -> Result<bool> {
    use std::os::unix::fs::MetadataExt;
    for path in exe.ancestors() {
        let meta = std::fs::metadata(path)?;
        let mode = meta.mode();
        let group_write = mode & 0o020 != 0 && meta.gid() != 0;
        // Un dossier collant appartenant à root (/tmp) n'empêche pas de
        // protéger ce qu'il contient.
        let others_write = mode & 0o002 != 0 && !(path != exe && mode & 0o1000 != 0);
        if meta.uid() != 0 || group_write || others_write {
            return Ok(false);
        }
    }
    Ok(true)
}

/// macOS : une application copiée dans /Applications appartient à
/// l'utilisateur qui l'a copiée (un administrateur) ; on exige ce dossier,
/// et qu'aucun élément du chemin ne soit modifiable par tous.
#[cfg(target_os = "macos")]
fn protected_location(exe: &Path) -> Result<bool> {
    use std::os::unix::fs::MetadataExt;
    if !exe.starts_with("/Applications") {
        return Ok(false);
    }
    for path in exe.ancestors() {
        if std::fs::metadata(path)?.mode() & 0o002 != 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Windows : l'exécutable doit se trouver dans Program Files, que seuls les
/// administrateurs peuvent modifier.
#[cfg(windows)]
fn protected_location(exe: &Path) -> Result<bool> {
    let protected = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
        .into_iter()
        .filter_map(std::env::var_os)
        .filter_map(|dir| std::fs::canonicalize(dir).ok())
        .any(|dir| exe.starts_with(dir));
    Ok(protected)
}

#[cfg(not(any(unix, windows)))]
fn protected_location(_exe: &Path) -> Result<bool> {
    Ok(true)
}

/// Arrête et supprime le service et la configuration de la machine
/// (droits d'administration). L'application recrée ensuite une
/// configuration réduite à la clé d'appareil, pour garder le numéro.
pub fn uninstall() -> Result<()> {
    imp::uninstall()?;
    let dir = config_dir();
    if dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("suppression de {}", dir.display()))?;
    }
    Ok(())
}

/// Relance `exe` avec `args` et les droits d'administration (pkexec, UAC,
/// ou la demande de mot de passe de macOS), et attend la fin.
pub fn run_elevated(exe: &Path, args: &[String]) -> Result<()> {
    imp::run_elevated(exe, args)
}

/// Superviseur : point d'entrée du service. Lance l'agent dans la session
/// graphique active et le relance si elle change. Ne rend la main qu'à
/// l'arrêt du service.
pub fn run_supervisor(exe: &Path, config_dir: &Path) -> Result<()> {
    imp::run_supervisor(exe, config_dir)
}

pub(crate) fn agent_args(config_dir: &Path) -> Vec<String> {
    vec![
        AGENT_ARG.into(),
        CONFIG_DIR_ARG.into(),
        config_dir.to_string_lossy().into_owned(),
    ]
}

// ------------------------------------------------------------------ Linux

#[cfg(target_os = "linux")]
mod imp {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};
    use std::time::Duration;

    use anyhow::{Context, Result, bail};

    use crate::quote_exec;

    const UNIT: &str = "synkeus.service";

    fn unit_path() -> PathBuf {
        PathBuf::from("/etc/systemd/system").join(UNIT)
    }

    pub fn is_installed() -> bool {
        unit_path().exists()
    }

    pub fn secure_config_dir(dir: &Path) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        // Traversable par tous (pour lire status.json), illisible sinon :
        // la configuration elle-même est en 0600.
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o711))?;
        Ok(())
    }

    fn systemctl(args: &[&str]) -> Result<()> {
        let status = Command::new("systemctl")
            .args(args)
            .status()
            .context("systemctl introuvable")?;
        if !status.success() {
            bail!("systemctl {} a échoué ({status})", args.join(" "));
        }
        Ok(())
    }

    pub fn install(exe: &Path, config_dir: &Path) -> Result<()> {
        let unit = format!(
            "[Unit]\n\
             Description=SynKeus - accès sans surveillance (service système)\n\
             Wants=network-online.target\n\
             After=network-online.target display-manager.service\n\
             \n\
             [Service]\n\
             ExecStart={} {} {} {}\n\
             Restart=always\n\
             RestartSec=5\n\
             \n\
             [Install]\n\
             WantedBy=graphical.target multi-user.target\n",
            quote_exec(&exe.to_string_lossy()),
            super::SERVICE_ARG,
            super::CONFIG_DIR_ARG,
            quote_exec(&config_dir.to_string_lossy()),
        );
        std::fs::write(unit_path(), unit).context("écriture de l'unité systemd")?;
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", "--now", UNIT])?;
        // Prise en compte d'un exécutable ou d'une configuration modifiés.
        systemctl(&["restart", UNIT])
    }

    pub fn uninstall() -> Result<()> {
        if is_installed() {
            let _ = systemctl(&["disable", "--now", UNIT]);
            std::fs::remove_file(unit_path()).context("suppression de l'unité systemd")?;
            let _ = systemctl(&["daemon-reload"]);
        }
        Ok(())
    }

    pub fn run_elevated(exe: &Path, args: &[String]) -> Result<()> {
        let status = Command::new("pkexec")
            .arg(exe)
            .args(args)
            .status()
            .context("pkexec introuvable : installez polkit, ou lancez la commande en root")?;
        match status.code() {
            Some(0) => Ok(()),
            Some(126 | 127) => bail!("autorisation refusée ou annulée"),
            _ => bail!("l'opération a échoué ({status})"),
        }
    }

    /// Affichage X11 à capturer, et son cookie d'accès.
    #[derive(Debug, Clone, PartialEq)]
    struct Target {
        display: String,
        xauthority: Option<String>,
    }

    fn loginctl(args: &[&str]) -> Option<String> {
        let out = Command::new("loginctl").args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn parse_properties(text: &str) -> HashMap<String, String> {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// Variables d'environnement d'un processus.
    fn environ(pid: &str) -> HashMap<String, String> {
        std::fs::read(format!("/proc/{pid}/environ"))
            .map(|b| {
                b.split(|&c| c == 0)
                    .filter_map(|kv| std::str::from_utf8(kv).ok()?.split_once('='))
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Cookie X11 de l'affichage : celui du chef de session, sinon celui
    /// de n'importe quel processus de cet affichage.
    fn find_xauthority(display: &str, leader: Option<&str>) -> Option<String> {
        if let Some(x) = leader.and_then(|pid| environ(pid).remove("XAUTHORITY")) {
            return Some(x);
        }
        let entries = std::fs::read_dir("/proc").ok()?;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let pid = name.to_string_lossy();
            if !pid.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let mut env = environ(&pid);
            if env.get("DISPLAY").map(String::as_str) == Some(display)
                && let Some(x) = env.remove("XAUTHORITY")
            {
                return Some(x);
            }
        }
        None
    }

    /// Session graphique active sur le poste local.
    fn active_target() -> Result<Target, String> {
        // Pour les essais : affichage imposé.
        if let Ok(display) = std::env::var("SYNKEUS_SERVICE_DISPLAY") {
            return Ok(Target {
                display,
                xauthority: std::env::var("SYNKEUS_SERVICE_XAUTHORITY").ok(),
            });
        }
        let list = loginctl(&["list-sessions", "--no-legend"]).ok_or("loginctl indisponible")?;
        let mut wayland = false;
        for id in list.lines().filter_map(|l| l.split_whitespace().next()) {
            let Some(props) = loginctl(&[
                "show-session",
                id,
                "-p",
                "Active",
                "-p",
                "Remote",
                "-p",
                "Type",
                "-p",
                "Display",
                "-p",
                "Leader",
            ]) else {
                continue;
            };
            let p = parse_properties(&props);
            if p.get("Active").map(String::as_str) != Some("yes") || p.get("Remote").map(String::as_str) == Some("yes")
            {
                continue;
            }
            match p.get("Type").map(String::as_str) {
                Some("x11") => {
                    let display = p.get("Display").cloned().unwrap_or_default();
                    if display.is_empty() {
                        continue;
                    }
                    let xauthority = find_xauthority(&display, p.get("Leader").map(String::as_str));
                    return Ok(Target { display, xauthority });
                }
                Some("wayland") => wayland = true,
                _ => {}
            }
        }
        Err(if wayland {
            "session Wayland active : la capture d'écran n'est possible que sous X11".into()
        } else {
            "aucune session graphique active".into()
        })
    }

    fn spawn(exe: &Path, config_dir: &Path, target: &Target) -> std::io::Result<Child> {
        let mut cmd = Command::new(exe);
        cmd.args(super::agent_args(config_dir))
            .env("DISPLAY", &target.display)
            .env_remove("WAYLAND_DISPLAY");
        match &target.xauthority {
            Some(x) => cmd.env("XAUTHORITY", x),
            None => cmd.env_remove("XAUTHORITY"),
        };
        cmd.spawn()
    }

    pub fn run_supervisor(exe: &Path, config_dir: &Path) -> Result<()> {
        let mut current: Option<(Target, Child)> = None;
        let mut last_problem = String::new();
        loop {
            let target = active_target();
            // Agent arrêté, ou session changée : on le remplace.
            let keep = match (&mut current, &target) {
                (Some((t, child)), Ok(new)) => t == new && matches!(child.try_wait(), Ok(None)),
                _ => false,
            };
            if !keep {
                if let Some((_, mut child)) = current.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                match &target {
                    Ok(t) => match spawn(exe, config_dir, t) {
                        Ok(child) => {
                            tracing::info!("agent lancé sur l'affichage {}", t.display);
                            last_problem.clear();
                            current = Some((t.clone(), child));
                        }
                        Err(e) => tracing::error!("lancement de l'agent : {e}"),
                    },
                    Err(problem) => {
                        if *problem != last_problem {
                            tracing::warn!("{problem}");
                            crate::machine::write_status(
                                config_dir,
                                &crate::machine::AgentStatus {
                                    status: "error".into(),
                                    message: Some(problem.clone()),
                                    ..Default::default()
                                },
                            );
                            last_problem = problem.clone();
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn properties() {
            let p = super::parse_properties("Active=yes\nType=x11\nDisplay=:0\nLeader=1234\n");
            assert_eq!(p["Type"], "x11");
            assert_eq!(p["Display"], ":0");
        }
    }
}

// ------------------------------------------------------------------ macOS

#[cfg(target_os = "macos")]
mod imp {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use anyhow::{Context, Result, bail};

    const LABEL: &str = "org.synkeus.agent";

    fn plist_path() -> PathBuf {
        PathBuf::from("/Library/LaunchAgents").join(format!("{LABEL}.plist"))
    }

    pub fn is_installed() -> bool {
        plist_path().exists()
    }

    pub fn secure_config_dir(dir: &Path) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        // launchd lance l'agent sous l'identité de l'utilisateur connecté
        // (ou de root dans la fenêtre de connexion) : le dossier doit lui
        // rester accessible.
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))?;
        // L'état, lui, est écrit par l'agent : créé ici, dans un dossier que
        // seul root modifie, il ne peut pas être remplacé par un lien.
        super::write_status(dir, &super::AgentStatus::default());
        Ok(())
    }

    fn launchctl(args: &[&str]) -> bool {
        Command::new("/bin/launchctl")
            .args(args)
            .status()
            .is_ok_and(|s| s.success())
    }

    /// Session graphique affichée, au sens de launchd (« gui/501 »). `None`
    /// devant la fenêtre de connexion.
    fn console_domain() -> Option<String> {
        use std::os::unix::fs::MetadataExt;
        let uid = std::fs::metadata("/dev/console").ok()?.uid();
        (uid != 0).then(|| format!("gui/{uid}"))
    }

    fn stop_agent() {
        if let Some(domain) = console_domain() {
            launchctl(&["bootout", &format!("{domain}/{LABEL}")]);
        }
    }

    pub fn install(exe: &Path, config_dir: &Path) -> Result<()> {
        let mut args = vec![exe.to_string_lossy().into_owned()];
        args.extend(super::agent_args(config_dir));
        let extra = "    <key>KeepAlive</key>\n    <true/>\n    <key>LimitLoadToSessionType</key>\n    <array>\n        <string>LoginWindow</string>\n        <string>Aqua</string>\n    </array>\n";
        std::fs::write(plist_path(), crate::launchd_plist(LABEL, &args, extra))
            .context("écriture de l'agent launchd")?;
        // Le fichier de configuration doit être lisible par l'agent.
        let config = config_dir.join("config.toml");
        if config.exists() {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o644))?;
        }
        // Démarré tout de suite dans la session ouverte ; launchd le lance
        // ensuite à chaque ouverture de session et dans la fenêtre de
        // connexion.
        stop_agent();
        if let Some(domain) = console_domain() {
            let plist = plist_path().to_string_lossy().into_owned();
            // L'arrêt de l'ancien agent n'est pas immédiat.
            let started = (0..10).any(|_| {
                launchctl(&["bootstrap", &domain, &plist]) || {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    false
                }
            });
            if !started {
                tracing::warn!("agent non démarré : il le sera à la prochaine ouverture de session");
            }
        }
        Ok(())
    }

    pub fn uninstall() -> Result<()> {
        if is_installed() {
            stop_agent();
            std::fs::remove_file(plist_path()).context("suppression de l'agent launchd")?;
        }
        Ok(())
    }

    /// Protège une valeur pour un script shell, entre apostrophes.
    fn sh_quote(s: &str) -> String {
        format!("'{}'", s.replace('\'', r"'\''"))
    }

    pub fn run_elevated(exe: &Path, args: &[String]) -> Result<()> {
        let mut script = sh_quote(&exe.to_string_lossy());
        for a in args {
            script.push(' ');
            script.push_str(&sh_quote(a));
        }
        let apple = format!(
            "do shell script \"{}\" with administrator privileges",
            script.replace('\\', "\\\\").replace('"', "\\\"")
        );
        let status = Command::new("osascript").args(["-e", &apple]).status()?;
        if !status.success() {
            bail!("autorisation refusée ou opération échouée");
        }
        Ok(())
    }

    pub fn run_supervisor(_exe: &Path, _config_dir: &Path) -> Result<()> {
        bail!("sous macOS, launchd lance l'agent directement")
    }
}

// ------------------------------------------------------------------ Windows

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use anyhow::Result;

    pub fn is_installed() -> bool {
        crate::windows::service_exists()
    }

    pub fn secure_config_dir(dir: &Path) -> Result<()> {
        crate::windows::secure_config_dir(dir)
    }

    pub fn install(exe: &Path, config_dir: &Path) -> Result<()> {
        crate::windows::install_service(exe, config_dir)
    }

    pub fn uninstall() -> Result<()> {
        crate::windows::uninstall_service()
    }

    pub fn run_elevated(exe: &Path, args: &[String]) -> Result<()> {
        crate::windows::run_elevated(exe, args)
    }

    pub fn run_supervisor(exe: &Path, config_dir: &Path) -> Result<()> {
        crate::windows::run_service(exe, config_dir)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod imp {
    use std::path::Path;

    use anyhow::{Result, bail};

    pub fn is_installed() -> bool {
        false
    }

    pub fn secure_config_dir(_dir: &Path) -> Result<()> {
        Ok(())
    }

    pub fn install(_exe: &Path, _config_dir: &Path) -> Result<()> {
        bail!("service système non pris en charge sur ce système")
    }

    pub fn uninstall() -> Result<()> {
        Ok(())
    }

    pub fn run_elevated(_exe: &Path, _args: &[String]) -> Result<()> {
        bail!("élévation de privilèges non prise en charge sur ce système")
    }

    pub fn run_supervisor(_exe: &Path, _config_dir: &Path) -> Result<()> {
        bail!("service système non pris en charge sur ce système")
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn executable_location() {
        // Programme du système : accepté.
        super::check_executable(std::path::Path::new("/usr/bin/env")).unwrap();
        // Programme de l'utilisateur : refusé (les tests ne tournent pas en root).
        let exe = std::env::current_exe().unwrap();
        let err = super::check_executable(&exe).unwrap_err().to_string();
        assert!(err.contains(".deb"), "{err}");
    }
}
