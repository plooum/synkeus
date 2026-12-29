//! Android : la souris devient un doigt, par le service d'accessibilité.
//! Bouton droit : Retour ; bouton du milieu : Accueil.

use super::{Button, single_char};
use crate::android;

type Result<T = ()> = std::result::Result<T, String>;

// `AccessibilityService.GLOBAL_ACTION_…`
const BACK: i32 = 1;
const HOME: i32 = 2;
const RECENTS: i32 = 3;

// `KeyEvent.META_…`
const META_SHIFT: i32 = 0x1;
const META_ALT: i32 = 0x2;
const META_CTRL: i32 = 0x1000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Held {
    /// Modificateur, gardé pour la touche suivante.
    Modifier(i32),
    Char(char),
    /// `KeyEvent.KEYCODE_…`
    Key(i32),
    /// Bouton du système.
    System(i32),
}

impl Held {
    pub fn is_modifier(&self) -> bool {
        // Un bouton du système ne se répète pas non plus.
        matches!(self, Held::Modifier(_) | Held::System(_))
    }
}

pub struct Injector {
    x: i32,
    y: i32,
    touching: bool,
    meta: i32,
}

impl Injector {
    pub fn new() -> Result<Self> {
        if !android::control_enabled() {
            return Err(
                "le service d'accessibilité de SynKeus n'est pas activé sur ce téléphone (Réglages de SynKeus)".into(),
            );
        }
        Ok(Self {
            x: 0,
            y: 0,
            touching: false,
            meta: 0,
        })
    }

    pub fn move_to(&mut self, x: i32, y: i32) -> Result {
        (self.x, self.y) = (x, y);
        if self.touching { android::touch(1, x, y) } else { Ok(()) }
    }

    pub fn button(&mut self, button: Button, down: bool) -> Result {
        match (button, down) {
            (Button::Left, _) => {
                self.touching = down;
                android::touch(if down { 0 } else { 2 }, self.x, self.y)
            }
            (Button::Right, true) => android::system_button(BACK),
            (Button::Middle, true) => android::system_button(HOME),
            _ => Ok(()),
        }
    }

    pub fn wheel(&mut self, dx: i32, dy: i32) -> Result {
        android::scroll(self.x, self.y, dx, dy)
    }

    /// Sans objet : seul Windows réserve Ctrl+Alt+Suppr.
    pub fn control_alt(&self) -> bool {
        false
    }

    pub fn resolve(&self, key: &str) -> Option<Held> {
        map_key(key)
    }

    pub fn press(&mut self, held: Held, _repeat: bool) -> Result {
        match held {
            Held::Modifier(meta) => {
                self.meta |= meta;
                Ok(())
            }
            // Raccourci : Ctrl+C, Ctrl+V…
            Held::Char(c) if self.meta & (META_CTRL | META_ALT) != 0 => match key_code(c) {
                Some(code) => android::press_key(code, self.meta),
                None => Ok(()),
            },
            Held::Char(c) => android::write_text(c.encode_utf8(&mut [0; 4])),
            Held::Key(code) => android::press_key(code, self.meta),
            Held::System(action) => android::system_button(action),
        }
    }

    pub fn release(&mut self, held: Held) -> Result {
        if let Held::Modifier(meta) = held {
            self.meta &= !meta;
        }
        Ok(())
    }
}

/// Traduit un `KeyboardEvent.key`.
fn map_key(key: &str) -> Option<Held> {
    Some(match key {
        "Shift" => Held::Modifier(META_SHIFT),
        "Control" => Held::Modifier(META_CTRL),
        "Alt" => Held::Modifier(META_ALT),
        "Escape" | "GoBack" => Held::System(BACK),
        "Meta" | "OS" | "GoHome" => Held::System(HOME),
        "AppSwitch" => Held::System(RECENTS),
        "ArrowUp" => Held::Key(19),
        "ArrowDown" => Held::Key(20),
        "ArrowLeft" => Held::Key(21),
        "ArrowRight" => Held::Key(22),
        "Tab" => Held::Key(61),
        "Enter" => Held::Key(66),
        "Backspace" => Held::Key(67),
        "PageUp" => Held::Key(92),
        "PageDown" => Held::Key(93),
        "Delete" => Held::Key(112),
        "Home" => Held::Key(122),
        "End" => Held::Key(123),
        _ => Held::Char(single_char(key)?),
    })
}

/// `KEYCODE_A` à `KEYCODE_Z`, `KEYCODE_0` à `KEYCODE_9`.
fn key_code(c: char) -> Option<i32> {
    match c.to_ascii_lowercase() {
        c @ 'a'..='z' => Some(29 + (c as i32 - 'a' as i32)),
        c @ '0'..='9' => Some(7 + (c as i32 - '0' as i32)),
        _ => None,
    }
}
