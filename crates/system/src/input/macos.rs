//! Souris et clavier simulés sous macOS (événements Quartz). Demande
//! l'autorisation « Accessibilité ».

use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use objc2_app_kit::NSEvent;
use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType,
    CGMouseButton, CGScrollEventUnit,
};

use super::{Button, single_char};
use crate::macos::{input_allowed, on_main};

type Result<T = ()> = std::result::Result<T, String>;

// Modificateurs : bit général et bit de la touche de gauche.
const SHIFT: u64 = 0x2_0000 | 0x02;
const CONTROL: u64 = 0x4_0000 | 0x01;
const OPTION: u64 = 0x8_0000 | 0x20;
const COMMAND: u64 = 0x10_0000 | 0x08;
/// Portés par les flèches, les touches de navigation et de fonction.
const NUMPAD: u64 = 0x20_0000;
const FUNCTION: u64 = 0x80_0000;
const NON_COALESCED: u64 = 0x100;

/// Lignes défilées par cran de molette.
const LINES: i32 = 3;
/// Écart (points) toléré entre les clics d'un double-clic.
const CLICK_SLOP: f64 = 4.0;

/// Touche pressée, à relâcher telle quelle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// Modificateur : code de touche, indice dans `MODIFIERS`.
    Modifier(usize),
    /// Touche, et drapeaux qui lui sont propres.
    Key(u16, u64),
    /// Caractère écrit tel quel ; le code de touche est indicatif.
    Char(u16, char),
}

impl Held {
    pub fn is_modifier(&self) -> bool {
        matches!(self, Held::Modifier(_))
    }
}

/// Code de touche et drapeaux de chaque modificateur.
const MODIFIERS: [(&str, u16, u64); 4] = [
    ("Shift", 56, SHIFT),
    ("Control", 59, CONTROL),
    ("Alt", 58, OPTION),
    ("Meta", 55, COMMAND),
];

pub struct Injector {
    source: Option<CFRetained<CGEventSource>>,
    /// Touche qui porte chaque caractère dans la disposition de cet
    /// ordinateur, pour les raccourcis.
    layout: HashMap<char, u16>,
    /// Combien de contrôleurs tiennent chaque modificateur.
    modifiers: [usize; 4],
    /// Dernière position donnée au pointeur : macOS ne l'applique qu'un peu
    /// plus tard, un clic qui la relirait aussitôt tomberait à côté.
    position: Option<CGPoint>,
    /// Boutons enfoncés, du premier au dernier.
    buttons: Vec<Button>,
    last_click: Option<(Button, CGPoint, Instant, i64)>,
    click_interval: Duration,
}

// SAFETY : l'injecteur n'est utilisé que par un fil à la fois ; une source
// d'événements n'est liée à aucun fil.
unsafe impl Send for Injector {}

impl Injector {
    pub fn new() -> Result<Self> {
        if !input_allowed(true) {
            return Err(
                "autorisez SynKeus dans Réglages Système → Confidentialité et sécurité → Accessibilité".to_string(),
            );
        }
        let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
        // La souris et le clavier de la personne assise devant restent actifs.
        CGEventSource::set_local_events_suppression_interval(source.as_deref(), 0.0);
        let layout = on_main(|_| read_layout()).filter(|l| !l.is_empty()).unwrap_or_else(|| {
            tracing::info!("disposition du clavier illisible : raccourcis selon la disposition américaine");
            us_layout()
        });
        Ok(Self {
            source,
            layout,
            modifiers: [0; 4],
            position: None,
            buttons: Vec::new(),
            last_click: None,
            click_interval: Duration::try_from_secs_f64(NSEvent::doubleClickInterval())
                .unwrap_or(Duration::from_millis(500)),
        })
    }

    /// Drapeaux des modificateurs enfoncés.
    fn flags(&self) -> u64 {
        MODIFIERS
            .iter()
            .zip(self.modifiers)
            .filter(|(_, n)| *n > 0)
            .fold(NON_COALESCED, |flags, ((_, _, f), _)| flags | f)
    }

    fn post(&self, event: Option<CFRetained<CGEvent>>, flags: u64) -> Result {
        let event = event.ok_or("événement refusé par macOS")?;
        CGEvent::set_flags(Some(&event), CGEventFlags(flags));
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        Ok(())
    }

    fn pointer(&self) -> CGPoint {
        self.position
            .unwrap_or_else(|| CGEvent::location(CGEvent::new(None).as_deref()))
    }

    /// Place le pointeur, en points du bureau (tous les écrans).
    pub fn move_to(&mut self, x: i32, y: i32) -> Result {
        let from = self.pointer();
        let to = CGPoint {
            x: f64::from(x),
            y: f64::from(y),
        };
        // Bouton enfoncé : un glissement, pas un simple déplacement.
        let (kind, button) = match self.buttons.first() {
            None => (CGEventType::MouseMoved, CGMouseButton::Left),
            Some(Button::Left) => (CGEventType::LeftMouseDragged, CGMouseButton::Left),
            Some(Button::Right) => (CGEventType::RightMouseDragged, CGMouseButton::Right),
            Some(Button::Middle) => (CGEventType::OtherMouseDragged, CGMouseButton::Center),
        };
        let event = CGEvent::new_mouse_event(self.source.as_deref(), kind, to, button);
        for (field, delta) in [
            (CGEventField::MouseEventDeltaX, to.x - from.x),
            (CGEventField::MouseEventDeltaY, to.y - from.y),
        ] {
            CGEvent::set_integer_value_field(event.as_deref(), field, delta as i64);
        }
        self.position = Some(to);
        self.post(event, self.flags())
    }

    pub fn button(&mut self, button: Button, down: bool) -> Result {
        let at = self.pointer();
        let (kind, number) = match (button, down) {
            (Button::Left, true) => (CGEventType::LeftMouseDown, CGMouseButton::Left),
            (Button::Left, false) => (CGEventType::LeftMouseUp, CGMouseButton::Left),
            (Button::Right, true) => (CGEventType::RightMouseDown, CGMouseButton::Right),
            (Button::Right, false) => (CGEventType::RightMouseUp, CGMouseButton::Right),
            (Button::Middle, true) => (CGEventType::OtherMouseDown, CGMouseButton::Center),
            (Button::Middle, false) => (CGEventType::OtherMouseUp, CGMouseButton::Center),
        };
        if down {
            // C'est à nous de compter les clics : macOS ne le fait pas pour
            // des événements simulés.
            let count = match self.last_click {
                Some((b, p, t, n))
                    if b == button
                        && t.elapsed() < self.click_interval
                        && (p.x - at.x).abs() <= CLICK_SLOP
                        && (p.y - at.y).abs() <= CLICK_SLOP =>
                {
                    n + 1
                }
                _ => 1,
            };
            self.last_click = Some((button, at, Instant::now(), count));
            self.buttons.push(button);
        } else {
            self.buttons.retain(|b| *b != button);
        }
        let clicks = self.last_click.map_or(1, |(.., n)| n);
        let event = CGEvent::new_mouse_event(self.source.as_deref(), kind, at, number);
        CGEvent::set_integer_value_field(event.as_deref(), CGEventField::MouseEventClickState, clicks);
        self.post(event, self.flags())
    }

    /// Molette, en crans (positif : vers le bas, vers la droite).
    pub fn wheel(&mut self, dx: i32, dy: i32) -> Result {
        let event = CGEvent::new_scroll_wheel_event2(
            self.source.as_deref(),
            CGScrollEventUnit::Line,
            2,
            -dy * LINES,
            -dx * LINES,
            0,
        );
        self.post(event, self.flags())
    }

    /// Ctrl et Alt sont enfoncés (par un contrôleur).
    pub fn control_alt(&self) -> bool {
        self.modifiers[1] > 0 && self.modifiers[2] > 0
    }

    /// Ce qu'il faut presser pour `key`, dans l'état actuel des
    /// modificateurs ; `None` si la touche est à ignorer.
    pub fn resolve(&self, key: &str) -> Option<Held> {
        let key = if key == "OS" { "Meta" } else { key };
        if let Some(i) = MODIFIERS.iter().position(|(name, ..)| *name == key) {
            return Some(Held::Modifier(i));
        }
        if let Some((code, flags)) = named(key) {
            return Some(Held::Key(code, flags));
        }
        let c = single_char(key)?;
        let code = self
            .layout
            .get(&c)
            .or_else(|| self.layout.get(&c.to_lowercase().next()?))
            .copied();
        let shortcut = self.modifiers[1..].iter().any(|n| *n > 0);
        Some(match code {
            Some(code) if shortcut => Held::Key(code, 0),
            _ => Held::Char(code.unwrap_or(0), c),
        })
    }

    pub fn press(&mut self, held: Held, repeat: bool) -> Result {
        if let Held::Modifier(i) = held {
            if repeat {
                return Ok(());
            }
            self.modifiers[i] += 1;
        }
        self.key(held, true, repeat)
    }

    pub fn release(&mut self, held: Held) -> Result {
        if let Held::Modifier(i) = held {
            self.modifiers[i] = self.modifiers[i].saturating_sub(1);
            // Un autre contrôleur le tient encore.
            if self.modifiers[i] > 0 {
                return Ok(());
            }
        }
        self.key(held, false, false)
    }

    fn key(&self, held: Held, down: bool, repeat: bool) -> Result {
        let (code, flags) = match held {
            Held::Modifier(i) => (MODIFIERS[i].1, self.flags()),
            Held::Key(code, flags) => (code, self.flags() | flags),
            // Le caractère est déjà le bon : sans modificateur, sauf Maj
            // pour une lettre.
            Held::Char(code, c) if c.is_ascii_alphabetic() => (code, letter_flags(self.flags(), c)),
            Held::Char(code, _) => (code, NON_COALESCED),
        };
        let event = CGEvent::new_keyboard_event(self.source.as_deref(), code, down);
        if let Held::Char(_, c) = held {
            let mut buf = [0u16; 2];
            let units = c.encode_utf16(&mut buf);
            // SAFETY : tampon valide, de la longueur indiquée.
            unsafe { CGEvent::keyboard_set_unicode_string(event.as_deref(), units.len() as _, units.as_ptr()) };
        }
        if repeat {
            CGEvent::set_integer_value_field(event.as_deref(), CGEventField::KeyboardEventAutorepeat, 1);
        }
        self.post(event, flags)
    }
}

/// Maj selon la lettre : une majuscule peut venir de Verr. Maj, enclenchée
/// chez le contrôleur seulement.
fn letter_flags(flags: u64, c: char) -> u64 {
    flags & !SHIFT | if c.is_ascii_uppercase() { SHIFT } else { 0 }
}

/// Codes des touches nommées (`HIToolbox/Events.h`), et leurs drapeaux.
fn named(key: &str) -> Option<(u16, u64)> {
    const ARROW: u64 = FUNCTION | NUMPAD;
    Some(match key {
        "Enter" => (36, 0),
        "Tab" => (48, 0),
        " " | "Spacebar" => (49, 0),
        "Backspace" => (51, 0),
        "Escape" => (53, 0),
        "ArrowLeft" => (123, ARROW),
        "ArrowRight" => (124, ARROW),
        "ArrowDown" => (125, ARROW),
        "ArrowUp" => (126, ARROW),
        "Home" => (115, FUNCTION),
        "PageUp" => (116, FUNCTION),
        "Delete" => (117, FUNCTION),
        "End" => (119, FUNCTION),
        "PageDown" => (121, FUNCTION),
        // Même place que « Aide » sur les anciens claviers Apple.
        "Insert" => (114, FUNCTION),
        "F1" => (122, FUNCTION),
        "F2" => (120, FUNCTION),
        "F3" => (99, FUNCTION),
        "F4" => (118, FUNCTION),
        "F5" => (96, FUNCTION),
        "F6" => (97, FUNCTION),
        "F7" => (98, FUNCTION),
        "F8" => (100, FUNCTION),
        "F9" => (101, FUNCTION),
        "F10" => (109, FUNCTION),
        "F11" => (103, FUNCTION),
        "F12" => (111, FUNCTION),
        "F13" => (105, FUNCTION),
        "F14" => (107, FUNCTION),
        "F15" => (113, FUNCTION),
        _ => return None,
    })
}

#[link(name = "Carbon", kind = "framework")]
#[allow(non_upper_case_globals, non_snake_case)]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
    fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8,
        code: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead_state: *mut u32,
        max: usize,
        length: *mut usize,
        out: *mut u16,
    ) -> i32;
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFRelease(object: *const c_void);
}

/// Lit la disposition active, sur le fil principal (macOS l'exige).
fn read_layout() -> HashMap<char, u16> {
    const DISPLAY: u16 = 3;
    const NO_DEAD_KEYS: u32 = 1;
    let mut map = HashMap::new();
    // SAFETY : la source est gardée pendant la lecture puis libérée ; ses
    // données lui appartiennent ; tampon de la taille annoncée.
    unsafe {
        let source = TISCopyCurrentKeyboardLayoutInputSource();
        if source.is_null() {
            return map;
        }
        let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
        if !data.is_null() {
            let layout = CFDataGetBytePtr(data);
            let keyboard = u32::from(LMGetKbdType());
            // Sans modificateur d'abord, puis Maj, Option, et les deux.
            for modifiers in [0, 0x02, 0x08, 0x0a] {
                // Au-delà : flèches et pavé numérique.
                for code in (0..=50).filter(|c| ![36, 48, 49].contains(c)) {
                    let (mut dead, mut length, mut out) = (0, 0, [0u16; 4]);
                    let status = UCKeyTranslate(
                        layout,
                        code,
                        DISPLAY,
                        modifiers,
                        keyboard,
                        NO_DEAD_KEYS,
                        &mut dead,
                        out.len(),
                        &mut length,
                        out.as_mut_ptr(),
                    );
                    if status == 0
                        && let Ok(text) = String::from_utf16(&out[..length.min(out.len())])
                        && let Some(c) = single_char(&text)
                    {
                        map.entry(c).or_insert(code);
                    }
                }
            }
        }
        CFRelease(source);
    }
    map
}

/// Disposition américaine, si celle de l'ordinateur ne peut pas être lue.
fn us_layout() -> HashMap<char, u16> {
    const ROWS: [(&str, &[u16]); 4] = [
        ("`1234567890-=", &[50, 18, 19, 20, 21, 23, 22, 26, 28, 25, 29, 27, 24]),
        ("qwertyuiop[]\\", &[12, 13, 14, 15, 17, 16, 32, 34, 31, 35, 33, 30, 42]),
        ("asdfghjkl;'", &[0, 1, 2, 3, 5, 4, 38, 40, 37, 41, 39]),
        ("zxcvbnm,./", &[6, 7, 8, 9, 11, 45, 46, 43, 47, 44]),
    ];
    ROWS.iter()
        .flat_map(|(chars, codes)| chars.chars().zip(codes.iter().copied()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn injector() -> Injector {
        Injector {
            source: None,
            layout: us_layout(),
            modifiers: [0; 4],
            position: None,
            buttons: Vec::new(),
            last_click: None,
            click_interval: Duration::from_millis(500),
        }
    }

    #[test]
    fn keys() {
        let mut i = injector();
        assert_eq!(i.layout.len(), 47);
        assert_eq!(i.resolve("Enter"), Some(Held::Key(36, 0)));
        assert_eq!(i.resolve("c"), Some(Held::Char(8, 'c')));
        assert_eq!(i.resolve("é"), Some(Held::Char(0, 'é')));
        assert_eq!(i.resolve("CapsLock"), None);
        // Commande+C, puis Commande+Maj+C : la touche elle-même.
        i.modifiers[3] = 1;
        assert_eq!(i.resolve("c"), Some(Held::Key(8, 0)));
        assert_eq!(i.resolve("C"), Some(Held::Key(8, 0)));
        assert_eq!(i.flags(), NON_COALESCED | COMMAND);
        assert_eq!(letter_flags(NON_COALESCED, 'A'), NON_COALESCED | SHIFT);
        assert_eq!(letter_flags(NON_COALESCED | SHIFT, 'a'), NON_COALESCED);
        assert!(i.resolve("Shift").unwrap().is_modifier());
        i.modifiers = [0, 1, 1, 0];
        assert!(i.control_alt());
    }

    #[test]
    fn current_layout() {
        // Les tests ne tournent pas sur le fil principal, où macOS exige
        // cette lecture : on vérifie seulement que l'attente se termine.
        assert!(on_main(|_| ()).is_none());
    }
}
