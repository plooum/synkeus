//! Fonctions propres à macOS : fil principal, autorisations de
//! confidentialité, session à l'écran.

use std::time::Duration;

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext,
};
use objc2_core_graphics::{
    CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess, CGSessionCopyCurrentDictionary,
};
use objc2_foundation::{NSActivityOptions, NSDictionary, NSNumber, NSProcessInfo, NSString, ns_string};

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

/// Exécute `work` dans un autre fil pendant que le fil principal traite les
/// événements d'AppKit ; le processus s'arrête à la fin de `work`.
pub fn run_with_main_loop(work: impl FnOnce() -> i32 + Send + 'static) -> i32 {
    let Some(mtm) = MainThreadMarker::new() else {
        return work();
    };
    let app = NSApplication::sharedApplication(mtm);
    // Ni icône dans le Dock, ni barre des menus.
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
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
