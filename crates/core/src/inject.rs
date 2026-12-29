//! Souris et clavier simulés sur l'hôte. Windows et macOS ont leur propre
//! code (`synkeus_system::input`) ; ailleurs, enigo (X11 et Wayland), présenté
//! ici de la même façon.

#[cfg(any(windows, target_os = "macos", target_os = "android"))]
pub use synkeus_system::input::{Button, Held, Injector};

/// Le système répète-t-il lui-même une touche simulée restée enfoncée ? Le
/// serveur X le fait ; Windows et macOS, non.
pub const SYSTEM_REPEATS: bool = !cfg!(any(windows, target_os = "macos", target_os = "android"));

#[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
pub use other::{Button, Held, Injector};

#[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
mod other {
    use enigo::{Axis, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};

    use super::x11::{Layout, Spot};

    pub use enigo::Button;

    type Result<T = ()> = std::result::Result<T, String>;

    /// Touche pressée, à relâcher telle quelle.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub enum Held {
        /// Touche nommée, ou caractère absent du clavier de cet ordinateur
        /// (enigo lui prête alors une touche inutilisée).
        Key(Key),
        /// Vraie touche qui porte le caractère (X11).
        Spot(Spot),
    }

    impl Held {
        pub fn is_modifier(&self) -> bool {
            matches!(self, Held::Key(Key::Shift | Key::Control | Key::Alt | Key::Meta))
        }
    }

    /// Modificateur changé le temps d'une touche, et son état d'origine.
    #[derive(Clone, Copy)]
    enum Forced {
        Shift(bool),
        Level3(u8),
        CapsLock,
    }

    pub struct Injector {
        enigo: Enigo,
        /// Disposition du clavier de cet ordinateur (X11).
        layout: Option<Layout>,
        forced: Vec<Forced>,
    }

    impl Injector {
        pub fn new() -> Result<Self> {
            Ok(Self {
                enigo: Enigo::new(&Settings::default()).map_err(|e| e.to_string())?,
                layout: Layout::open(),
                forced: Vec::new(),
            })
        }

        /// Rend leur état aux modificateurs changés pour la touche précédente.
        fn restore(&mut self) -> Result {
            for forced in std::mem::take(&mut self.forced) {
                match forced {
                    Forced::Shift(down) => self.enigo.key(Key::Shift, direction(down)),
                    Forced::Level3(code) => self.enigo.raw(code.into(), Direction::Release),
                    Forced::CapsLock => {
                        self.set_caps_lock(true);
                        Ok(())
                    }
                }
                .map_err(|e| e.to_string())?;
            }
            Ok(())
        }

        fn set_caps_lock(&self, on: bool) {
            if let Some(layout) = &self.layout {
                layout.set_caps_lock(on);
            }
        }

        /// Met Maj, AltGr et Verr. Maj dans l'état où la touche donne le bon
        /// caractère : celui du contrôleur ne convient pas toujours (Verr. Maj
        /// enclenchée d'un seul côté, dispositions différentes). Ils le restent
        /// jusqu'à l'événement suivant, pour que la touche tenue se répète à
        /// l'identique.
        fn adjust(&mut self, held: Held) -> Result {
            let Some(state) = self.layout.as_ref().and_then(Layout::state) else {
                return Ok(());
            };
            // Raccourci : la touche compte, pas le caractère.
            if state.shortcut {
                return Ok(());
            }
            let unlock = match held {
                Held::Spot(spot) => spot.unlock,
                // Verr. Maj changerait aussi la touche prêtée par enigo.
                Held::Key(Key::Unicode(c)) => c.is_lowercase(),
                Held::Key(_) => return Ok(()),
            };
            if unlock && state.caps_lock {
                self.set_caps_lock(false);
                self.forced.push(Forced::CapsLock);
            }
            let Held::Spot(spot) = held else { return Ok(()) };
            if spot.shift != state.shift {
                self.enigo
                    .key(Key::Shift, direction(spot.shift))
                    .map_err(|e| e.to_string())?;
                self.forced.push(Forced::Shift(state.shift));
            }
            if let Some(code) = spot.level3
                && !state.level3
            {
                self.enigo
                    .raw(code.into(), Direction::Press)
                    .map_err(|e| e.to_string())?;
                self.forced.push(Forced::Level3(code));
            }
            Ok(())
        }

        pub fn move_to(&mut self, x: i32, y: i32) -> Result {
            self.enigo.move_mouse(x, y, Coordinate::Abs).map_err(|e| e.to_string())
        }

        pub fn button(&mut self, button: Button, down: bool) -> Result {
            self.enigo.button(button, direction(down)).map_err(|e| e.to_string())
        }

        pub fn wheel(&mut self, dx: i32, dy: i32) -> Result {
            for (n, axis) in [(dy, Axis::Vertical), (dx, Axis::Horizontal)] {
                if n != 0 {
                    self.enigo.scroll(n, axis).map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        }

        /// Sans objet : seul Windows réserve Ctrl+Alt+Suppr.
        pub fn control_alt(&self) -> bool {
            false
        }

        pub fn resolve(&self, key: &str) -> Option<Held> {
            let key = map_key(key)?;
            if let (Key::Unicode(c), Some(layout)) = (key, &self.layout)
                && let Some(spot) = layout.find(c)
            {
                return Some(Held::Spot(spot));
            }
            Some(Held::Key(key))
        }

        pub fn press(&mut self, held: Held, _repeat: bool) -> Result {
            self.restore()?;
            self.adjust(held)?;
            self.send(held, Direction::Press)
        }

        pub fn release(&mut self, held: Held) -> Result {
            self.restore()?;
            self.send(held, Direction::Release)
        }

        fn send(&mut self, held: Held, direction: Direction) -> Result {
            match held {
                Held::Key(key) => self.enigo.key(key, direction),
                Held::Spot(spot) => self.enigo.raw(spot.code.into(), direction),
            }
            .map_err(|e| e.to_string())
        }
    }

    fn direction(down: bool) -> Direction {
        if down { Direction::Press } else { Direction::Release }
    }

    /// Traduit `KeyboardEvent.key` (touche logique, selon la disposition du
    /// clavier du contrôleur) en touche à simuler.
    fn map_key(key: &str) -> Option<Key> {
        let k = match key {
            "Enter" => Key::Return,
            "Backspace" => Key::Backspace,
            "Tab" => Key::Tab,
            "Escape" => Key::Escape,
            " " | "Spacebar" => Key::Space,
            "ArrowUp" => Key::UpArrow,
            "ArrowDown" => Key::DownArrow,
            "ArrowLeft" => Key::LeftArrow,
            "ArrowRight" => Key::RightArrow,
            "Home" => Key::Home,
            "End" => Key::End,
            "PageUp" => Key::PageUp,
            "PageDown" => Key::PageDown,
            "Delete" => Key::Delete,
            "Shift" => Key::Shift,
            "Control" => Key::Control,
            "Alt" => Key::Alt,
            "Meta" | "OS" => Key::Meta,
            "Insert" => Key::Insert,
            "PrintScreen" => Key::PrintScr,
            "Pause" => Key::Pause,
            // Keysym `Menu`, sans nom dans enigo.
            "ContextMenu" => Key::Other(0xff67),
            "F1" => Key::F1,
            "F2" => Key::F2,
            "F3" => Key::F3,
            "F4" => Key::F4,
            "F5" => Key::F5,
            "F6" => Key::F6,
            "F7" => Key::F7,
            "F8" => Key::F8,
            "F9" => Key::F9,
            "F10" => Key::F10,
            "F11" => Key::F11,
            "F12" => Key::F12,
            // Verrouillage majuscules, AltGr et touches mortes : le caractère
            // final est déjà transmis tel quel par la touche suivante.
            _ => {
                let mut chars = key.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) if !c.is_control() => Key::Unicode(c),
                    _ => return None,
                }
            }
        };
        Some(k)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn keys() {
            assert_eq!(map_key("a"), Some(Key::Unicode('a')));
            assert_eq!(map_key("é"), Some(Key::Unicode('é')));
            assert_eq!(map_key("Enter"), Some(Key::Return));
            assert_eq!(map_key("ContextMenu"), Some(Key::Other(0xff67)));
            assert_eq!(map_key("Dead"), None);
            assert_eq!(map_key("CapsLock"), None);
            assert_eq!(map_key("AltGraph"), None);
        }
    }
}

/// Disposition du clavier d'un serveur X11 : la vraie touche de chaque
/// caractère. enigo ne connaît que les caractères tapés sans modificateur ; il
/// donne aux autres, majuscules comprises, une touche inutilisée, que des
/// programmes ignorent (visionneuse d'une machine virtuelle, par exemple).
#[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
mod x11 {
    use x11rb::connection::Connection;
    use x11rb::protocol::xkb::{ConnectionExt, Group, ID, KeySymMap, KeyType, MapPart, VMod};
    use x11rb::protocol::xproto::ModMask;
    use x11rb::rust_connection::RustConnection;

    /// Keysym d'AltGr (`ISO_Level3_Shift`).
    const LEVEL3_SHIFT: u32 = 0xfe03;

    const SHIFT: u8 = 1 << 0;
    const LOCK: u8 = 1 << 1;
    const CONTROL: u8 = 1 << 2;
    const ALT: u8 = 1 << 3;
    const SUPER: u8 = 1 << 6;
    const LEVEL3: u8 = 1 << 7;

    /// Où se trouve un caractère sur le clavier, et ce qu'il faut tenir.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Spot {
        pub code: u8,
        pub shift: bool,
        /// AltGr nécessaire : sa touche.
        pub level3: Option<u8>,
        /// Impossible tant que Verr. Maj est enclenchée.
        pub unlock: bool,
    }

    /// Modificateurs enfoncés ou enclenchés.
    pub struct State {
        pub shift: bool,
        pub caps_lock: bool,
        pub level3: bool,
        /// Ctrl, Alt ou Super.
        pub shortcut: bool,
    }

    pub struct Layout {
        conn: RustConnection,
        min: u8,
        max: u8,
    }

    impl Layout {
        /// `None` sans X11, ou sous Wayland (enigo y parle au compositeur).
        pub fn open() -> Option<Self> {
            if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
                return None;
            }
            let (conn, _) = x11rb::connect(None).ok()?;
            let supported = conn.xkb_use_extension(1, 0).ok()?.reply().ok()?.supported;
            let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
            supported.then_some(Self { conn, min, max })
        }

        /// Modificateurs, et groupe actif (disposition choisie).
        fn modifiers(&self) -> Option<(u8, u8)> {
            let state = self.conn.xkb_get_state(ID::USE_CORE_KBD.into()).ok()?.reply().ok()?;
            Some((u16::from(state.mods) as u8, state.group.into()))
        }

        pub fn state(&self) -> Option<State> {
            let (mods, _) = self.modifiers()?;
            Some(State {
                shift: mods & SHIFT != 0,
                caps_lock: mods & LOCK != 0,
                level3: mods & LEVEL3 != 0,
                shortcut: mods & (CONTROL | ALT | SUPER) != 0,
            })
        }

        pub fn set_caps_lock(&self, on: bool) {
            let none = ModMask::from(0u16);
            let locks = if on { ModMask::LOCK } else { none };
            let sent = self.conn.xkb_latch_lock_state(
                ID::USE_CORE_KBD.into(),
                ModMask::LOCK,
                locks,
                false,
                Group::M1,
                none,
                false,
                0,
            );
            if let Err(e) =
                sent.and_then(|cookie| cookie.check().map_err(|_| x11rb::errors::ConnectionError::UnknownError))
            {
                tracing::debug!("Verr. Maj : {e}");
            }
        }

        /// Disposition relue à chaque touche : la personne sur place peut en
        /// changer.
        pub fn find(&self, c: char) -> Option<Spot> {
            let (mods, group) = self.modifiers()?;
            let nothing = MapPart::from(0u16);
            #[rustfmt::skip]
            let reply = self.conn.xkb_get_map(
                ID::USE_CORE_KBD.into(), MapPart::KEY_TYPES | MapPart::KEY_SYMS, nothing,
                0, 0, self.min, self.max - self.min + 1, 0, 0, 0, 0, VMod::from(0u16), 0, 0, 0, 0, 0, 0,
            );
            let reply = reply.ok()?.reply().ok()?;
            let map = Map {
                first: reply.first_key_sym,
                keys: reply.map.syms_rtrn?,
                types: reply.map.types_rtrn?,
            };
            map.locate(c, group, mods & !(SHIFT | LEVEL3 | CONTROL | ALT | SUPER))
        }
    }

    /// Touches du clavier, à partir du code `first`, et leurs types : le
    /// caractère que donne chacune selon les modificateurs.
    struct Map {
        first: u8,
        keys: Vec<KeySymMap>,
        types: Vec<KeyType>,
    }

    impl Map {
        /// Cherche la touche qui donne `c`, si possible sans AltGr. `locked` :
        /// verrouillages en cours.
        fn locate(&self, c: char, group: u8, locked: u8) -> Option<Spot> {
            let unlocked = (locked & LOCK != 0).then_some(locked & !LOCK);
            for (locks, unlock) in [(Some(locked), false), (unlocked, true)] {
                let Some(locks) = locks else { continue };
                for held in [0, SHIFT, LEVEL3, SHIFT | LEVEL3] {
                    let level3 = if held & LEVEL3 == 0 {
                        None
                    } else {
                        Some(self.code(|k| self.keysym(k, group, locks) == Some(LEVEL3_SHIFT))?)
                    };
                    if let Some(code) = self.code(|k| self.char(k, group, locks | held) == Some(c)) {
                        return Some(Spot {
                            code,
                            shift: held & SHIFT != 0,
                            level3,
                            unlock,
                        });
                    }
                }
            }
            None
        }

        fn code(&self, pred: impl Fn(&KeySymMap) -> bool) -> Option<u8> {
            let index = self.keys.iter().position(pred)?;
            self.first.checked_add(index.try_into().ok()?)
        }

        /// Type de la touche dans ce groupe, et premier de ses keysyms.
        fn group<'a>(&'a self, key: &KeySymMap, group: u8) -> Option<(&'a KeyType, usize)> {
            let count = key.group_info & 0x0f;
            let group = match (group < count, key.group_info >> 6) {
                _ if count == 0 => return None,
                (true, _) => group,
                (false, 0) => group % count,
                (false, 1) => count - 1,
                // Autre groupe désigné par la touche.
                _ => Some(key.group_info >> 4 & 3).filter(|g| *g < count).unwrap_or(0),
            };
            let kind = self.types.get(usize::from(*key.kt_index.get(usize::from(group))?))?;
            Some((kind, usize::from(group) * usize::from(key.width)))
        }

        fn keysym(&self, key: &KeySymMap, group: u8, mods: u8) -> Option<u32> {
            let (kind, start) = self.group(key, group)?;
            let used = mods & u16::from(kind.mods_mask) as u8;
            let level = kind
                .map
                .iter()
                .find(|e| e.active && u16::from(e.mods_mask) as u8 == used)
                .map_or(0, |e| e.level);
            key.syms.get(start + usize::from(level)).copied()
        }

        fn char(&self, key: &KeySymMap, group: u8, mods: u8) -> Option<char> {
            let c = keysym_char(self.keysym(key, group, mods)?)?;
            // Verr. Maj, quand le type de la touche n'en tient pas compte : le
            // programme met lui-même la lettre en majuscule.
            let (kind, _) = self.group(key, group)?;
            if mods & LOCK != 0 && u16::from(kind.mods_mask) as u8 & LOCK == 0 {
                let mut upper = c.to_uppercase();
                return upper.next().filter(|_| upper.next().is_none()).or(Some(c));
            }
            Some(c)
        }
    }

    /// Caractère d'un keysym : Latin-1, Unicode, et les anciens codes courants
    /// en Europe de l'Ouest.
    fn keysym_char(sym: u32) -> Option<char> {
        match sym {
            0x20..=0x7e | 0xa0..=0xff => char::from_u32(sym),
            0x0100_0100..=0x0110_ffff => char::from_u32(sym - 0x0100_0000),
            0x20ac => Some('€'),
            0x13bc => Some('Œ'),
            0x13bd => Some('œ'),
            0x13be => Some('Ÿ'),
            _ => None,
        }
    }

    #[cfg(test)]
    mod tests {
        use x11rb::protocol::xkb::KTMapEntry;

        use super::*;

        fn kind(mods: u8, levels: &[(u8, u8)]) -> KeyType {
            let mask = |m: u8| ModMask::from(u16::from(m));
            let entry = |&(m, level): &(u8, u8)| KTMapEntry {
                active: true,
                mods_mask: mask(m),
                level,
                mods_mods: mask(m),
                mods_vmods: VMod::from(0u16),
            };
            KeyType {
                mods_mask: mask(mods),
                mods_mods: mask(mods),
                mods_vmods: VMod::from(0u16),
                num_levels: 4,
                has_preserve: false,
                map: levels.iter().map(entry).collect(),
                preserve: Vec::new(),
            }
        }

        /// Quelques touches d'un ordinateur à deux dispositions, française puis
        /// américaine. Types : 0, sans AltGr ; 1, lettres ; 2, avec AltGr.
        fn map() -> Map {
            let key = |types: [u8; 2], fr: [u32; 3], us: [u32; 3]| KeySymMap {
                kt_index: [types[0], types[1], 0, 0],
                group_info: 2,
                width: 3,
                syms: [fr, us].concat(),
            };
            Map {
                first: 10,
                keys: vec![
                    key([0, 0], [0x26, 0x31, 0], [0x31, 0x21, 0]),
                    key([2, 0], [0xe9, 0x32, 0x7e], [0x32, 0x40, 0]),
                    key([2, 0], [0xe0, 0x30, 0x40], [0x30, 0x29, 0]),
                    key([1, 0], [0x6d, 0x4d, 0], [0x3b, 0x3a, 0]),
                    key([0, 0], [LEVEL3_SHIFT; 3], [0; 3]),
                ],
                types: vec![
                    kind(SHIFT, &[(SHIFT, 1)]),
                    kind(SHIFT | LOCK, &[(SHIFT, 1), (LOCK, 1)]),
                    kind(SHIFT | LEVEL3, &[(SHIFT, 1), (LEVEL3, 2)]),
                ],
            }
        }

        fn spot(code: u8, shift: bool, level3: Option<u8>, unlock: bool) -> Option<Spot> {
            Some(Spot {
                code,
                shift,
                level3,
                unlock,
            })
        }

        #[test]
        fn characters_on_their_real_key() {
            let map = map();
            assert_eq!(map.locate('m', 0, 0), spot(13, false, None, false));
            assert_eq!(map.locate('M', 0, 0), spot(13, true, None, false));
            assert_eq!(map.locate('1', 0, 0), spot(10, true, None, false));
            assert_eq!(map.locate('@', 0, 0), spot(12, false, Some(14), false));
            assert_eq!(map.locate('ê', 0, 0), None, "absent du clavier");
            // Seconde disposition.
            assert_eq!(map.locate('1', 1, 0), spot(10, false, None, false));
            assert_eq!(map.locate('@', 1, 0), spot(11, true, None, false));
            assert_eq!(map.locate('m', 1, 0), None);
        }

        #[test]
        fn caps_lock() {
            let map = map();
            assert_eq!(map.locate('M', 0, LOCK), spot(13, false, None, false));
            assert_eq!(map.locate('m', 0, LOCK), spot(13, true, None, false));
            assert_eq!(map.locate('1', 0, LOCK), spot(10, true, None, false));
            // La touche donnerait « É » : Verr. Maj est levée un instant.
            assert_eq!(map.locate('é', 0, LOCK), spot(11, false, None, true));
            assert_eq!(map.locate('É', 0, LOCK), spot(11, false, None, false));
        }

        #[test]
        fn keysyms() {
            assert_eq!(keysym_char(0x20ac), Some('€'));
            assert_eq!(keysym_char(0x0100_20ac), Some('€'));
            assert_eq!(keysym_char(0xffe1), None, "Maj");
            assert_eq!(keysym_char(0), None);
        }
    }
}
