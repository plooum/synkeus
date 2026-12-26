//! Souris et clavier simulés sur l'hôte. Windows et macOS ont leur propre
//! code (`synkeus_system::input`) ; ailleurs, enigo (X11 et Wayland), présenté
//! ici de la même façon.

#[cfg(any(windows, target_os = "macos"))]
pub use synkeus_system::input::{Button, Held, Injector};

/// Le système répète-t-il lui-même une touche simulée restée enfoncée ? Le
/// serveur X le fait ; Windows et macOS, non.
pub const SYSTEM_REPEATS: bool = !cfg!(any(windows, target_os = "macos"));

#[cfg(not(any(windows, target_os = "macos")))]
pub use other::{Button, Held, Injector};

#[cfg(not(any(windows, target_os = "macos")))]
mod other {
    use enigo::{Axis, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};

    pub use enigo::Button;

    type Result<T = ()> = std::result::Result<T, String>;

    /// Touche pressée, à relâcher telle quelle.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Held(Key);

    impl Held {
        pub fn is_modifier(&self) -> bool {
            matches!(self.0, Key::Shift | Key::Control | Key::Alt | Key::Meta)
        }
    }

    pub struct Injector(Enigo);

    impl Injector {
        pub fn new() -> Result<Self> {
            Enigo::new(&Settings::default()).map(Self).map_err(|e| e.to_string())
        }

        pub fn move_to(&mut self, x: i32, y: i32) -> Result {
            self.0.move_mouse(x, y, Coordinate::Abs).map_err(|e| e.to_string())
        }

        pub fn button(&mut self, button: Button, down: bool) -> Result {
            self.0.button(button, direction(down)).map_err(|e| e.to_string())
        }

        pub fn wheel(&mut self, dx: i32, dy: i32) -> Result {
            for (n, axis) in [(dy, Axis::Vertical), (dx, Axis::Horizontal)] {
                if n != 0 {
                    self.0.scroll(n, axis).map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        }

        /// Sans objet : seul Windows réserve Ctrl+Alt+Suppr.
        pub fn control_alt(&self) -> bool {
            false
        }

        pub fn resolve(&self, key: &str) -> Option<Held> {
            map_key(key).map(Held)
        }

        pub fn press(&mut self, held: Held, _repeat: bool) -> Result {
            self.0.key(held.0, Direction::Press).map_err(|e| e.to_string())
        }

        pub fn release(&mut self, held: Held) -> Result {
            self.0.key(held.0, Direction::Release).map_err(|e| e.to_string())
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
            assert_eq!(map_key("Dead"), None);
            assert_eq!(map_key("CapsLock"), None);
            assert_eq!(map_key("AltGraph"), None);
        }
    }
}
