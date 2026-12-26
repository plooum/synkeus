//! Fonctions propres à macOS : fil principal, autorisations de
//! confidentialité, session à l'écran.

use std::time::Duration;

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSBitmapImageRep, NSDeviceRGBColorSpace,
    NSGraphicsContext, NSRunningApplication,
};
use objc2_core_graphics::{
    CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess, CGSessionCopyCurrentDictionary,
    CGWindowListCopyWindowInfo, CGWindowListOption,
};
use objc2_foundation::{
    NSActivityOptions, NSArray, NSBundle, NSDictionary, NSDistributedNotificationCenter, NSNotification, NSNumber,
    NSObject, NSProcessInfo, NSString, ns_string,
};

/// Exécute `work` sur le fil principal et en attend le résultat ; `None` si
/// le fil principal ne répond pas (programme sans boucle d'événements).
/// AppKit et les dispositions de clavier ne s'utilisent que depuis ce fil :
/// ailleurs, macOS arrête le programme.
pub fn on_main<T: Send + 'static>(work: impl FnOnce(MainThreadMarker) -> T + Send + 'static) -> Option<T> {
    if let Some(mtm) = MainThreadMarker::new() {
        return Some(work(mtm));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    on_main_later(move |mtm| drop(tx.send(work(mtm))));
    rx.recv_timeout(Duration::from_secs(2)).ok()
}

/// Exécute `work` sur le fil principal, sans attendre.
pub fn on_main_later(work: impl FnOnce(MainThreadMarker) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        work(MainThreadMarker::new().expect("la file principale s'exécute sur le fil principal"));
    });
}

define_class!(
    // SAFETY : NSObject n'impose rien à ses sous-classes, et celle-ci
    // n'implémente pas `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SynkeusSansFenetre"]
    struct Headless;

    unsafe impl NSObjectProtocol for Headless {}

    unsafe impl NSApplicationDelegate for Headless {
        /// Demandé plus tôt, c'est sans effet pour un programme qui, comme le
        /// service, vient d'un paquet d'application : macOS l'affiche dans le
        /// Dock à la fin de son lancement.
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _: &NSNotification) {
            hide_from_dock(self.mtm());
        }

        /// Le service système et l'application sont le même paquet : quand on
        /// ouvre SynKeus alors que seul le service tourne, macOS le croit déjà
        /// lancé et s'adresse au service. C'est à lui d'ouvrir l'application.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _: &NSApplication, _: bool) -> bool {
            open_application();
            // En l'« ouvrant », macOS a remis le service dans le Dock.
            hide_from_dock(self.mtm());
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(1));
                on_main_later(hide_from_dock);
            });
            false
        }
    }
);

/// Ni icône dans le Dock, ni barre des menus.
fn hide_from_dock(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    // AppKit ignore la demande s'il croit la chose déjà faite, alors que
    // macOS a pu changer ce programme de catégorie de son côté.
    let this = ProcessSerialNumber { high: 0, low: 2 };
    // SAFETY : `this` désigne le processus courant (kCurrentProcess), vers
    // kProcessTransformToUIElementApplication.
    let status = unsafe { TransformProcessType(&this, 4) };
    tracing::debug!("retrait du Dock : {status}");
}

/// Demande à l'application, déjà lancée, de montrer sa fenêtre.
const SHOW: &str = "org.synkeus.client.afficher";

/// Montre l'application, ou la lance si elle ne l'est pas.
fn open_application() {
    let bundle = NSBundle::mainBundle();
    let Some(id) = bundle.bundleIdentifier() else {
        return;
    };
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id)
        .iter()
        .any(|a| {
            a.processIdentifier() != std::process::id().cast_signed()
                && a.activationPolicy() == NSApplicationActivationPolicy::Regular
        });
    if running {
        // SAFETY : notification sans données.
        unsafe {
            NSDistributedNotificationCenter::defaultCenter().postNotificationName_object_userInfo_deliverImmediately(
                &NSString::from_str(SHOW),
                None,
                None,
                true,
            );
        }
        return;
    }
    // `-n` : une instance de plus, à côté du service.
    let path = bundle.bundlePath().to_string();
    match std::process::Command::new("/usr/bin/open").args(["-n", &path]).spawn() {
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => tracing::warn!("ouverture de l'application : {e}"),
    }
}

/// Appelle `show` quand le service système demande de montrer l'application.
pub fn on_show_request(show: impl Fn() + 'static) {
    let block = block2::RcBlock::new(move |_: std::ptr::NonNull<NSNotification>| show());
    // SAFETY : sans file précisée, le bloc est appelé par le fil principal,
    // celui des notifications entre programmes.
    let observer = unsafe {
        NSDistributedNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(&NSString::from_str(SHOW)),
            None,
            None,
            &block,
        )
    };
    // Pour toute la vie du processus.
    std::mem::forget(observer);
}

/// Place et taille des fenêtres de ce processus à l'écran, selon le système.
/// Pour les essais.
pub fn own_windows() -> Vec<(i32, i32, i32, i32)> {
    let Some(list) = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly, 0) else {
        return Vec::new();
    };
    // SAFETY : un CFArray est un NSArray ; celui-ci contient des dictionnaires
    // dont les clés sont des chaînes.
    let list: &NSArray<NSDictionary<NSString, AnyObject>> = unsafe { &*(&raw const *list).cast() };
    let number = |d: &NSDictionary<NSString, AnyObject>, key: &str| {
        d.objectForKey(&NSString::from_str(key))
            .and_then(|v| v.downcast::<NSNumber>().ok())
            .map(|v| v.intValue())
    };
    list.iter()
        .filter(|w| number(w, "kCGWindowOwnerPID") == Some(std::process::id().cast_signed()))
        .filter_map(|w| {
            let bounds = w.objectForKey(ns_string!("kCGWindowBounds"))?;
            // SAFETY : documenté comme un dictionnaire aux clés de texte.
            let b: &NSDictionary<NSString, AnyObject> = unsafe { &*Retained::as_ptr(&bounds).cast() };
            Some((
                number(b, "X")?,
                number(b, "Y")?,
                number(b, "Width")?,
                number(b, "Height")?,
            ))
        })
        .collect()
}

/// Exécute `work` dans un autre fil pendant que le fil principal traite les
/// événements d'AppKit ; le processus s'arrête à la fin de `work`.
pub fn run_with_main_loop(work: impl FnOnce() -> i32 + Send + 'static) -> i32 {
    let Some(mtm) = MainThreadMarker::new() else {
        return work();
    };
    let app = NSApplication::sharedApplication(mtm);
    hide_from_dock(mtm);
    // SAFETY : signature de `init` de NSObject.
    let delegate: Retained<Headless> = unsafe { msg_send![Headless::alloc(mtm), init] };
    // L'application ne retient pas son délégué : il vit autant que `app.run`.
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    std::thread::Builder::new()
        .name("synkeus-principal".into())
        .spawn(move || {
            let code = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or(101);
            std::process::exit(code)
        })
        .expect("création du fil de travail");
    app.run();
    0
}

/// Garde l'application réactive quand sa fenêtre est cachée : sans cela,
/// macOS la met en sommeil (« App Nap »), et elle perd sa connexion.
pub fn stay_responsive() {
    let reason = ns_string!("Prise en main à distance");
    let activity = NSProcessInfo::processInfo()
        .beginActivityWithOptions_reason(NSActivityOptions::UserInitiatedAllowingIdleSystemSleep, reason);
    // Pour toute la vie du processus.
    std::mem::forget(activity);
}

/// Dessine avec AppKit dans une image de `width` × `height` pixels, vide au
/// départ (origine en bas à gauche). Renvoie l'image, et ses pixels RGBA
/// prémultipliés de haut en bas. Sur le fil principal.
pub fn draw(width: usize, height: usize, paint: impl FnOnce()) -> Option<(Retained<NSBitmapImageRep>, Vec<u8>)> {
    let row = width * 4;
    // SAFETY : sans tampon fourni, l'image alloue le sien, de `row * height`
    // octets ; il lui appartient et n'est lu que pendant cet appel.
    unsafe {
        let rep = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            width as isize,
            height as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            row as isize,
            32,
        )?;
        let data = rep.bitmapData();
        if data.is_null() {
            return None;
        }
        std::ptr::write_bytes(data, 0, row * height);
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        paint();
        context.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();
        let pixels = std::slice::from_raw_parts(rep.bitmapData(), row * height).to_vec();
        Some((rep, pixels))
    }
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrustedWithOptions(options: *const AnyObject) -> u8;
    fn TransformProcessType(process: *const ProcessSerialNumber, state: u32) -> i32;
}

#[repr(C)]
struct ProcessSerialNumber {
    high: u32,
    low: u32,
}

/// Autorisation « Accessibilité » (souris et clavier). `ask` : si elle
/// manque, macOS propose d'ouvrir les réglages.
pub fn input_allowed(ask: bool) -> bool {
    let options: Retained<NSDictionary<NSString, NSNumber>> = NSDictionary::from_slices(
        &[ns_string!("AXTrustedCheckOptionPrompt")],
        &[&*NSNumber::new_bool(ask)],
    );
    // SAFETY : un NSDictionary est un CFDictionary, vivant pendant l'appel.
    unsafe { AXIsProcessTrustedWithOptions(Retained::as_ptr(&options).cast()) != 0 }
}

/// Autorisation « Enregistrement de l'écran ». Sans elle, une capture ne
/// montre que le fond d'écran, sans erreur.
pub fn screen_allowed(ask: bool) -> bool {
    CGPreflightScreenCaptureAccess() || (ask && CGRequestScreenCaptureAccess())
}

/// La session de ce processus est-elle celle affichée à l'écran ? Avec la
/// permutation rapide d'utilisateur, plusieurs sessions restent ouvertes.
pub fn session_on_console() -> bool {
    let Some(info) = CGSessionCopyCurrentDictionary() else {
        return false;
    };
    // SAFETY : un CFDictionary est un NSDictionary ; ses clés sont des chaînes.
    let info: &NSDictionary<NSString, AnyObject> = unsafe { &*(&raw const *info).cast() };
    info.objectForKey(ns_string!("kCGSSessionOnConsoleKey"))
        .and_then(|v| v.downcast::<NSNumber>().ok())
        .is_some_and(|v| v.boolValue())
}
