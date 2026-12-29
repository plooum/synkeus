//! Fonctions propres à Windows : clé `Run`, service SCM, lancement de
//! l'agent dans la session de la console, élévation UAC, bureau d'entrée.

use std::cell::Cell;
use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept, ServiceErrorControl,
    ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState,
    ServiceStatus, ServiceType, UserEventCode,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_CANCELLED, GENERIC_ALL, HANDLE};
use windows_sys::Win32::Security::{
    DuplicateTokenEx, SecurityImpersonation, SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID,
    TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY, TokenPrimary, TokenSessionId,
};
use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW, SYNCHRONIZE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW,
    RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, HDESK, OpenInputDesktop, SetThreadDesktop};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateMutexW, CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenMutexW,
    OpenProcessToken, PROCESS_INFORMATION, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

const SERVICE_NAME: &str = "Synkeus";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Synkeus";
const STILL_ACTIVE: u32 = 259;
const MARKED_FOR_DELETE: i32 = 1072;
/// Commande envoyée au service : simuler Ctrl+Alt+Suppr.
const SECURE_ATTENTION: u32 = 200;

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

/// Protège un argument selon les règles de `CommandLineToArgvW`.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

fn command_line(exe: &Path, args: &[String]) -> String {
    let mut line = quote_arg(&exe.to_string_lossy());
    for a in args {
        line.push(' ');
        line.push_str(&quote_arg(a));
    }
    line
}

// ------------------------------------------------------------------ clé Run

/// Valeur `Synkeus` de la clé `Run` de l'utilisateur.
pub fn run_value() -> Option<String> {
    let key = wide(RUN_KEY);
    let name = wide(RUN_VALUE);
    let mut buf = vec![0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY : tampons valides, taille en octets.
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if err != 0 {
        return None;
    }
    let len = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Écrit (`Some`) ou supprime (`None`) la valeur `Synkeus` de la clé `Run`.
pub fn set_run_value(command: Option<&str>) -> Result<()> {
    let key = wide(RUN_KEY);
    let name = wide(RUN_VALUE);
    let err = match command {
        Some(cmd) => {
            let data = wide(cmd);
            // SAFETY : chaîne terminée par un zéro, taille en octets.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    data.as_ptr().cast(),
                    (data.len() * 2) as u32,
                )
            }
        }
        None => {
            if run_value().is_none() {
                return Ok(());
            }
            // SAFETY : chaînes terminées par un zéro.
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
        }
    };
    if err != 0 {
        bail!("registre : erreur {err}");
    }
    Ok(())
}

// ------------------------------------------------------------------ mise à l'échelle

/// Coordonnées en pixels réels pour tout le processus. Sans cela, avec un
/// affichage à 125 % ou plus, Windows réduirait les dimensions de l'écran et
/// la position de la souris. À appeler avant de créer une fenêtre.
pub fn process_dpi_aware() {
    // SAFETY : fonction sans pointeur ; un échec (déjà réglé) est sans effet.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Même réglage, pour le fil courant seulement.
pub fn thread_dpi_aware() {
    // SAFETY : fonction sans pointeur.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

// ------------------------------------------------------------------ Ctrl+Alt+Suppr

/// Demande au service système de simuler Ctrl+Alt+Suppr. Windows réserve
/// cette combinaison : seul un service peut la produire.
pub fn request_secure_attention() -> Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let service = manager
        .open_service(SERVICE_NAME, ServiceAccess::USER_DEFINED_CONTROL)
        .context("service système absent")?;
    service.notify(UserEventCode::from_raw(SECURE_ATTENTION).expect("code valide"))?;
    Ok(())
}

/// Dans le service : simule Ctrl+Alt+Suppr dans la session de la console.
fn secure_attention() -> Result<()> {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";
    const VALUE: &str = "SoftwareSASGeneration";
    /// Bit de la stratégie qui l'autorise aux services.
    const SERVICES: u32 = 1;
    let (key, value) = (wide(KEY), wide(VALUE));
    let set = |policy: u32| {
        // SAFETY : chaînes terminées par un zéro ; valeur de quatre octets.
        unsafe {
            RegSetKeyValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                REG_DWORD,
                (&raw const policy).cast(),
                size_of::<u32>() as u32,
            )
        }
    };
    let mut policy = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY : tampon de quatre octets, comme annoncé.
    let known = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut policy).cast(),
            &mut size,
        )
    } == 0;
    // Par défaut, Windows ignore les demandes des programmes. On l'autorise
    // le temps de celle-ci, puis on remet la stratégie comme elle était.
    let allowed = known && policy & SERVICES != 0;
    if !allowed {
        let err = set(policy | SERVICES);
        if err != 0 {
            bail!("stratégie SoftwareSASGeneration : erreur {err}");
        }
    }
    let name = wide("sas.dll");
    // SAFETY : bibliothèque de Windows, cherchée dans System32 seulement ;
    // `SendSAS` prend un BOOL et ne renvoie rien.
    let sent = unsafe {
        let library = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        (!library.is_null())
            .then(|| GetProcAddress(library, c"SendSAS".as_ptr().cast()))
            .flatten()
            .map(|f| {
                let send: unsafe extern "system" fn(i32) = std::mem::transmute(f);
                send(0);
            })
    };
    if !allowed {
        // Windows traite la demande après coup.
        std::thread::sleep(Duration::from_secs(1));
        if known {
            set(policy);
        } else {
            // SAFETY : chaînes terminées par un zéro.
            unsafe { RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr()) };
        }
    }
    sent.context("sas.dll introuvable")
}

// ------------------------------------------------------------------ bureau d'entrée

thread_local! {
    static DESKTOP: Cell<HDESK> = const { Cell::new(std::ptr::null_mut()) };
}

/// Rattache le fil au bureau qui reçoit les entrées (bureau normal, écran
/// de connexion, invite UAC). Nécessite le compte SYSTEM pour les bureaux
/// sécurisés ; sans effet en cas d'échec.
pub fn follow_input_desktop() {
    thread_dpi_aware();
    // SAFETY : appels Win32 simples ; le descripteur précédent n'est fermé
    // qu'une fois le nouveau bureau attaché.
    unsafe {
        let desk = OpenInputDesktop(0, 0, GENERIC_ALL);
        if desk.is_null() {
            return;
        }
        if SetThreadDesktop(desk) == 0 {
            CloseDesktop(desk);
            return;
        }
        let previous = DESKTOP.with(|d| d.replace(desk));
        if !previous.is_null() {
            CloseDesktop(previous);
        }
    }
}

// ------------------------------------------------------------------ mise à jour

/// L'application vient-elle du paquet .msi (voir `windows/service.wxs`) ?
pub fn installed_by_msi() -> bool {
    let (key, name) = (wide(r"Software\SynKeus"), wide("Msi"));
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY : tampon de quatre octets, comme annoncé.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        ) == 0
    }
}

/// Fait supprimer un fichier, ou un dossier alors vide, au prochain
/// démarrage de Windows (droits d'administration).
pub fn delete_at_reboot(path: &Path) {
    let path = wide(path);
    // SAFETY : chaîne terminée par un zéro ; destination nulle : suppression.
    unsafe { MoveFileExW(path.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
}

const SESSION_MUTEX: &str = r"Global\SynkeusSession";
static HELD: Mutex<Option<usize>> = Mutex::new(None);

/// Tant qu'il existe, le service n'installe rien.
pub fn hold_updates(session: bool) {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let name = wide(SESSION_MUTEX);
    // SAFETY : chaîne terminée par un zéro ; descripteur fermé une seule fois.
    unsafe {
        match (session, held.take()) {
            (true, None) => {
                let mutex = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
                *held = (!mutex.is_null()).then_some(mutex as usize);
            }
            (true, open) => *held = open,
            (false, Some(mutex)) => drop(CloseHandle(mutex as HANDLE)),
            (false, None) => {}
        }
    }
}

pub fn updates_held() -> bool {
    let name = wide(SESSION_MUTEX);
    // SAFETY : chaîne terminée par un zéro ; descripteur refermé aussitôt.
    unsafe {
        let mutex = OpenMutexW(SYNCHRONIZE, 0, name.as_ptr());
        if mutex.is_null() {
            // Il existe, mais appartient à quelqu'un d'autre.
            return std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED as i32);
        }
        CloseHandle(mutex);
        true
    }
}

// ------------------------------------------------------------------ élévation

/// Relance `exe` en administrateur (invite UAC) et attend sa fin.
pub fn run_elevated(exe: &Path, args: &[String]) -> Result<()> {
    let verb = wide("runas");
    let file = wide(exe);
    let params = wide(args.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" "));
    // SAFETY : structure initialisée à zéro puis remplie ; chaînes vivantes
    // pendant l'appel.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_CANCELLED as i32) {
                bail!("autorisation refusée ou annulée");
            }
            bail!("élévation impossible : {err}");
        }
        if info.hProcess.is_null() {
            bail!("processus élevé introuvable");
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        if code != 0 {
            bail!("l'opération a échoué (code {code})");
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ installation

pub fn service_exists() -> bool {
    ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .and_then(|m| m.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS))
        .is_ok()
}

fn icacls(args: &[&OsStr]) -> Result<()> {
    let status = Command::new("icacls")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .context("icacls introuvable")?;
    if !status.success() {
        bail!("icacls a échoué ({status})");
    }
    Ok(())
}

/// Dossier réservé à SYSTEM et aux administrateurs ; `status.json` reste
/// lisible par les utilisateurs.
pub fn secure_config_dir(dir: &Path) -> Result<()> {
    icacls(&[
        dir.as_os_str(),
        OsStr::new("/inheritance:r"),
        OsStr::new("/grant:r"),
        OsStr::new("*S-1-5-18:(OI)(CI)F"),
        OsStr::new("/grant:r"),
        OsStr::new("*S-1-5-32-544:(OI)(CI)F"),
        OsStr::new("/grant:r"),
        OsStr::new("*S-1-5-32-545:(RX)"),
    ])?;
    let status = dir.join("status.json");
    if !status.exists() {
        std::fs::write(&status, b"{}")?;
    }
    icacls(&[status.as_os_str(), OsStr::new("/grant"), OsStr::new("*S-1-5-32-545:R")])
}

pub fn install_service(exe: &Path, config_dir: &Path) -> Result<()> {
    uninstall_service()?;
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )?;
    let info = ServiceInfo {
        name: SERVICE_NAME.into(),
        display_name: "SynKeus (accès sans surveillance)".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe.to_path_buf(),
        launch_arguments: vec![
            super::machine::SERVICE_ARG.into(),
            super::machine::CONFIG_DIR_ARG.into(),
            config_dir.as_os_str().to_os_string(),
        ],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    };
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS;
    let mut created = manager.create_service(&info, access);
    // L'ancien service ne disparaît qu'une fois refermé par tous les
    // programmes qui le consultent.
    for _ in 0..20 {
        match &created {
            Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(MARKED_FOR_DELETE) => {
                std::thread::sleep(Duration::from_millis(500));
                created = manager.create_service(&info, access);
            }
            _ => break,
        }
    }
    let service = created?;
    service.set_description(
        "Prise en main à distance SynKeus : accès sans surveillance, même avant l'ouverture d'une session.",
    )?;
    service.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 3600)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![
            ServiceAction {
                action_type: ServiceActionType::Restart,
                delay: Duration::from_secs(5),
            };
            3
        ]),
    })?;
    service.start::<&OsStr>(&[])?;
    Ok(())
}

pub fn uninstall_service() -> Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let Ok(service) = manager.open_service(
        SERVICE_NAME,
        ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE,
    ) else {
        return Ok(());
    };
    if service.query_status()?.current_state != ServiceState::Stopped {
        let _ = service.stop();
        for _ in 0..50 {
            if service.query_status()?.current_state == ServiceState::Stopped {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    service.delete()?;
    Ok(())
}

// ------------------------------------------------------------------ service

static TARGET: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();

define_windows_service!(ffi_service_main, service_main);

/// Point d'entrée du service, appelé par le gestionnaire de services.
pub fn run_service(exe: &Path, config_dir: &Path) -> Result<()> {
    let _ = TARGET.set((exe.to_path_buf(), config_dir.to_path_buf()));
    service_dispatcher::start(SERVICE_NAME, ffi_service_main).context("le gestionnaire de services est injoignable")
}

fn service_main(_arguments: Vec<OsString>) {
    if let Err(e) = service_loop() {
        tracing::error!("service : {e:#}");
    }
}

/// Ce que le gestionnaire de services demande à la boucle du service.
enum Order {
    Stop,
    SecureAttention,
}

fn service_loop() -> Result<()> {
    let (exe, config_dir) = TARGET.get().cloned().context("service mal initialisé")?;
    let (tx, rx) = mpsc::channel();
    let handler = move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = tx.send(Order::Stop);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::UserEvent(code) if code.to_raw() == SECURE_ATTENTION => {
            let _ = tx.send(Order::SecureAttention);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let status = service_control_handler::register(SERVICE_NAME, handler)?;
    let report = |state, accept| {
        status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accept,
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::from_secs(5),
            process_id: None,
        })
    };
    report(
        ServiceState::Running,
        ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
    )?;

    let line = command_line(&exe, &super::machine::agent_args(&config_dir));
    let mut agent: Option<Agent> = None;
    let mut last_attention: Option<Instant> = None;
    loop {
        // SAFETY : fonction sans paramètre.
        let session = unsafe { WTSGetActiveConsoleSessionId() };
        let alive = agent.as_ref().is_some_and(|a| a.session == session && a.running());
        if !alive {
            agent.take();
            if session != u32::MAX {
                match Agent::spawn(session, &line) {
                    Ok(a) => agent = Some(a),
                    Err(e) => tracing::error!("lancement de l'agent dans la session {session} : {e:#}"),
                }
            }
        }
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Order::Stop) => break,
            // Tout programme local peut le demander : pas en rafale.
            Ok(Order::SecureAttention) if last_attention.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) => {
                last_attention = Some(Instant::now());
                if let Err(e) = secure_attention() {
                    tracing::error!("Ctrl+Alt+Suppr : {e:#}");
                }
            }
            Ok(Order::SecureAttention) | Err(_) => {}
        }
    }
    drop(agent);
    report(ServiceState::Stopped, ServiceControlAccept::empty())?;
    Ok(())
}

/// Agent lancé dans une session ; arrêté à l'abandon.
struct Agent {
    session: u32,
    process: HANDLE,
}

impl Agent {
    /// Lance l'agent dans `session` avec le jeton SYSTEM du service.
    fn spawn(session: u32, line: &str) -> Result<Self> {
        let mut line = wide(line);
        let mut desktop = wide(r"winsta0\default");
        // SAFETY : descripteurs fermés dans tous les cas ; structures
        // initialisées à zéro ; chaînes vivantes pendant les appels.
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_SESSIONID | TOKEN_ADJUST_DEFAULT,
                &mut token,
            ) == 0
            {
                bail!("OpenProcessToken : {}", std::io::Error::last_os_error());
            }
            let mut primary: HANDLE = std::ptr::null_mut();
            let ok = DuplicateTokenEx(
                token,
                0x0200_0000, // MAXIMUM_ALLOWED
                std::ptr::null(),
                SecurityImpersonation,
                TokenPrimary,
                &mut primary,
            );
            CloseHandle(token);
            if ok == 0 {
                bail!("DuplicateTokenEx : {}", std::io::Error::last_os_error());
            }
            let session_id = session;
            if SetTokenInformation(
                primary,
                TokenSessionId,
                (&raw const session_id).cast::<c_void>(),
                size_of::<u32>() as u32,
            ) == 0
            {
                let err = std::io::Error::last_os_error();
                CloseHandle(primary);
                bail!("SetTokenInformation : {err}");
            }
            let mut startup: STARTUPINFOW = std::mem::zeroed();
            startup.cb = size_of::<STARTUPINFOW>() as u32;
            startup.lpDesktop = desktop.as_mut_ptr();
            let mut info: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessAsUserW(
                primary,
                std::ptr::null(),
                line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                CREATE_NO_WINDOW,
                std::ptr::null(),
                std::ptr::null(),
                &startup,
                &mut info,
            );
            CloseHandle(primary);
            if ok == 0 {
                bail!("CreateProcessAsUserW : {}", std::io::Error::last_os_error());
            }
            CloseHandle(info.hThread);
            Ok(Self {
                session,
                process: info.hProcess,
            })
        }
    }

    fn running(&self) -> bool {
        let mut code = 0u32;
        // SAFETY : descripteur de processus valide tant que `self` vit.
        unsafe { GetExitCodeProcess(self.process, &mut code) != 0 && code == STILL_ACTIVE }
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        // SAFETY : descripteur de processus valide, fermé une seule fois.
        unsafe {
            TerminateProcess(self.process, 0);
            WaitForSingleObject(self.process, 5000);
            CloseHandle(self.process);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::quote_arg;

    #[test]
    fn quoting() {
        assert_eq!(quote_arg("simple"), "simple");
        assert_eq!(
            quote_arg(r"C:\Program Files\Synkeus\synkeus.exe"),
            r#""C:\Program Files\Synkeus\synkeus.exe""#
        );
        assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote_arg(r"C:\dossier avec espace\"), r#""C:\dossier avec espace\\""#);
        assert_eq!(quote_arg(""), r#""""#);
    }
}
