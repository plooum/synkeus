//! Souris et clavier simulés sous Windows (`SendInput`).

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT,
    MapVirtualKeyExW, SendInput, VIRTUAL_KEY, VK_APPS, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END,
    VK_ESCAPE, VK_F1, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PAUSE, VK_PRIOR, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SNAPSHOT, VK_SPACE, VK_TAB, VK_UP, VkKeyScanExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WHEEL_DELTA,
};

use super::{Button, single_char};

type Result<T = ()> = std::result::Result<T, String>;

/// Touche pressée, à relâcher telle quelle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Vk(VIRTUAL_KEY),
    /// Lettre ou chiffre, et l'état de Maj qui donne ce caractère : celui du
    /// contrôleur ne convient pas toujours (Verr. Maj d'un seul côté).
    Typed(VIRTUAL_KEY, bool),
    /// Caractère écrit sans passer par une touche.
    Char(char),
}

impl Held {
    pub fn is_modifier(&self) -> bool {
        matches!(self, Held::Vk(VK_SHIFT | VK_CONTROL | VK_MENU | VK_LWIN))
    }
}

/// Modificateurs enfoncés par les contrôleurs (compte par touche).
#[derive(Default)]
struct Modifiers {
    shift: usize,
    control: usize,
    alt: usize,
    win: usize,
}

impl Modifiers {
    fn count(&mut self, vk: VIRTUAL_KEY) -> Option<&mut usize> {
        match vk {
            VK_SHIFT => Some(&mut self.shift),
            VK_CONTROL => Some(&mut self.control),
            VK_MENU => Some(&mut self.alt),
            VK_LWIN => Some(&mut self.win),
            _ => None,
        }
    }
}

pub struct Injector {
    modifiers: Modifiers,
}

impl Injector {
    pub fn new() -> Result<Self> {
        Ok(Self {
            modifiers: Modifiers::default(),
        })
    }

    /// Place le pointeur, en pixels du bureau (tous les écrans).
    pub fn move_to(&mut self, x: i32, y: i32) -> Result {
        // SAFETY : fonctions sans effet de bord.
        let (vx, vy, vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        send(&[mouse(flags, 0, normalized(x - vx, vw), normalized(y - vy, vh))])
    }

    pub fn button(&mut self, button: Button, down: bool) -> Result {
        let flags = match (button, down) {
            (Button::Left, true) => MOUSEEVENTF_LEFTDOWN,
            (Button::Left, false) => MOUSEEVENTF_LEFTUP,
            (Button::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
            (Button::Middle, false) => MOUSEEVENTF_MIDDLEUP,
            (Button::Right, true) => MOUSEEVENTF_RIGHTDOWN,
            (Button::Right, false) => MOUSEEVENTF_RIGHTUP,
        };
        send(&[mouse(flags, 0, 0, 0)])
    }

    /// Molette, en crans (positif : vers le bas, vers la droite).
    pub fn wheel(&mut self, dx: i32, dy: i32) -> Result {
        let step = WHEEL_DELTA as i32;
        let mut inputs = Vec::new();
        if dy != 0 {
            inputs.push(mouse(MOUSEEVENTF_WHEEL, -dy * step, 0, 0));
        }
        if dx != 0 {
            inputs.push(mouse(MOUSEEVENTF_HWHEEL, dx * step, 0, 0));
        }
        send(&inputs)
    }

    /// Ctrl et Alt sont enfoncés (par un contrôleur).
    pub fn control_alt(&self) -> bool {
        self.modifiers.control > 0 && self.modifiers.alt > 0
    }

    /// Ce qu'il faut presser pour `key`, dans l'état actuel des
    /// modificateurs ; `None` si la touche est à ignorer.
    pub fn resolve(&self, key: &str) -> Option<Held> {
        if let Some(vk) = named(key) {
            return Some(Held::Vk(vk));
        }
        let c = single_char(key)?;
        let m = &self.modifiers;
        let shortcut = m.control > 0 || m.alt > 0 || m.win > 0;
        // Lettres et chiffres : la vraie touche si elle donne ce caractère,
        // pour les programmes qui lisent les touches et non le texte. Le
        // reste (accents, @, €, touches mortes…) est écrit directement.
        if (shortcut || c.is_ascii_alphanumeric())
            && let Some((vk, shift_state)) = scan(c)
        {
            if shortcut {
                return Some(Held::Vk(vk));
            }
            // Verr. Maj inverse les lettres. Son effet sur les chiffres dépend
            // de la disposition : ils sont alors écrits directement.
            let (letter, caps) = (c.is_ascii_alphabetic(), caps_lock());
            if shift_state <= 1 && (letter || !caps) {
                return Some(Held::Typed(vk, (shift_state == 1) != (letter && caps)));
            }
        }
        Some(Held::Char(c))
    }

    pub fn press(&mut self, held: Held, repeat: bool) -> Result {
        if !repeat
            && let Held::Vk(vk) = held
            && let Some(n) = self.modifiers.count(vk)
        {
            *n += 1;
        }
        // Maj changée juste le temps de la frappe.
        let held_shift = self.modifiers.shift > 0;
        if let Held::Typed(vk, shift) = held
            && shift != held_shift
        {
            let mut inputs = vk_inputs(VK_SHIFT, shift);
            inputs.extend(vk_inputs(vk, true));
            inputs.extend(vk_inputs(VK_SHIFT, held_shift));
            return send(&inputs);
        }
        key(held, true)
    }

    pub fn release(&mut self, held: Held) -> Result {
        if let Held::Vk(vk) = held
            && let Some(n) = self.modifiers.count(vk)
        {
            *n = n.saturating_sub(1);
            // Un autre contrôleur la tient encore.
            if *n > 0 {
                return Ok(());
            }
        }
        key(held, false)
    }
}

/// Position dans l'intervalle 0 à 65535 qui couvre tout le bureau, au milieu
/// du pixel visé : Windows arrondit vers le bas en faisant le calcul inverse.
fn normalized(offset: i32, size: i32) -> i32 {
    let size = i64::from(size.max(1));
    let offset = i64::from(offset).clamp(0, size - 1);
    ((offset * 65536 + 32768) / size).min(65535) as i32
}

fn mouse(flags: u32, data: i32, dx: i32, dy: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as _,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn keyboard(vk: VIRTUAL_KEY, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn vk_inputs(vk: VIRTUAL_KEY, down: bool) -> Vec<INPUT> {
    let up = if down { 0 } else { KEYEVENTF_KEYUP };
    // SAFETY : fonctions sans pointeur.
    let scan = unsafe { MapVirtualKeyExW(vk.into(), MAPVK_VK_TO_VSC, layout()) } as u16;
    let extended = if is_extended(vk) { KEYEVENTF_EXTENDEDKEY } else { 0 };
    vec![keyboard(vk, scan, up | extended)]
}

fn key(held: Held, down: bool) -> Result {
    match held {
        Held::Vk(vk) | Held::Typed(vk, _) => send(&vk_inputs(vk, down)),
        Held::Char(c) => {
            let up = if down { 0 } else { KEYEVENTF_KEYUP };
            let mut buf = [0u16; 2];
            let inputs: Vec<INPUT> = c
                .encode_utf16(&mut buf)
                .iter()
                .map(|&unit| keyboard(0, unit, up | KEYEVENTF_UNICODE))
                .collect();
            send(&inputs)
        }
    }
}

fn send(inputs: &[INPUT]) -> Result {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY : tableau valide, avec sa longueur et la taille d'un élément.
    let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        // Fenêtre lancée en administrateur, bureau sécurisé…
        Err(format!(
            "entrée refusée par Windows ({})",
            std::io::Error::last_os_error()
        ))
    }
}

/// Disposition du clavier de la fenêtre active.
fn layout() -> *mut std::ffi::c_void {
    // SAFETY : fonctions sans pointeur, ou pointeur nul admis.
    unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut())) }
}

fn caps_lock() -> bool {
    // SAFETY : fonction sans pointeur.
    unsafe { GetKeyState(VK_CAPITAL.into()) & 1 != 0 }
}

/// Touche qui porte `c` dans la disposition active, et modificateurs à tenir
/// (1 : Maj, 2 : Ctrl, 4 : Alt).
fn scan(c: char) -> Option<(VIRTUAL_KEY, u8)> {
    let unit = u16::try_from(u32::from(c)).ok()?;
    // SAFETY : fonction sans pointeur.
    let found = unsafe { VkKeyScanExW(unit, layout()) };
    (found != -1).then_some(((found & 0xff) as VIRTUAL_KEY, (found >> 8) as u8))
}

fn named(key: &str) -> Option<VIRTUAL_KEY> {
    Some(match key {
        "Enter" => VK_RETURN,
        "Backspace" => VK_BACK,
        "Tab" => VK_TAB,
        "Escape" => VK_ESCAPE,
        " " | "Spacebar" => VK_SPACE,
        "ArrowUp" => VK_UP,
        "ArrowDown" => VK_DOWN,
        "ArrowLeft" => VK_LEFT,
        "ArrowRight" => VK_RIGHT,
        "Home" => VK_HOME,
        "End" => VK_END,
        "PageUp" => VK_PRIOR,
        "PageDown" => VK_NEXT,
        "Insert" => VK_INSERT,
        "Delete" => VK_DELETE,
        "PrintScreen" => VK_SNAPSHOT,
        "Pause" => VK_PAUSE,
        "ContextMenu" => VK_APPS,
        "Shift" => VK_SHIFT,
        "Control" => VK_CONTROL,
        "Alt" => VK_MENU,
        "Meta" | "OS" => VK_LWIN,
        _ => {
            let n: u16 = key.strip_prefix('F')?.parse().ok()?;
            return (1..=24).contains(&n).then(|| VK_F1 + n - 1);
        }
    })
}

/// Touches à signaler comme « étendues », pour ne pas être confondues avec
/// celles du pavé numérique.
fn is_extended(vk: VIRTUAL_KEY) -> bool {
    matches!(
        vk,
        VK_UP
            | VK_DOWN
            | VK_LEFT
            | VK_RIGHT
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_INSERT
            | VK_DELETE
            | VK_SNAPSHOT
            | VK_LWIN
            | VK_APPS
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pixel_is_reachable() {
        for size in [1, 800, 1366, 1920, 3840, 5760, 7680] {
            for offset in 0..size {
                let n = i64::from(normalized(offset, size));
                assert_eq!(n * i64::from(size) / 65536, i64::from(offset), "{offset} sur {size}");
            }
        }
        assert_eq!(normalized(-5, 100), normalized(0, 100));
        assert_eq!(normalized(500, 100), normalized(99, 100));
    }

    #[test]
    fn keys() {
        let mut i = Injector::new().unwrap();
        assert_eq!(i.resolve("Enter"), Some(Held::Vk(VK_RETURN)));
        assert_eq!(i.resolve("F12"), Some(Held::Vk(VK_F1 + 11)));
        assert_eq!(i.resolve("F"), i.resolve("F"));
        assert_eq!(i.resolve("é"), Some(Held::Char('é')));
        assert_eq!(i.resolve("@"), Some(Held::Char('@')));
        // Majuscule sans Maj (Verr. Maj du contrôleur) : la vraie touche.
        assert_eq!(i.resolve("A"), Some(Held::Typed(u16::from(b'A'), !caps_lock())));
        assert_eq!(i.resolve("a"), Some(Held::Typed(u16::from(b'A'), caps_lock())));
        assert_eq!(i.resolve("AltGraph"), None);
        assert_eq!(i.resolve("Dead"), None);
        assert!(!i.control_alt());
        // Ctrl+C : la touche, pas le caractère.
        i.modifiers.control = 1;
        assert_eq!(i.resolve("c"), Some(Held::Vk(u16::from(b'C'))));
        i.modifiers.alt = 1;
        assert!(i.control_alt());
        assert!(Held::Vk(VK_SHIFT).is_modifier() && !Held::Vk(VK_RETURN).is_modifier());
    }
}
