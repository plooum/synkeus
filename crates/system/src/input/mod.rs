//! Souris et clavier simulés, sous Windows, macOS et Android (sous Linux, le cœur
//! passe par enigo : X11 ou Wayland).
//!
//! Les touches arrivent telles que le navigateur les nomme
//! (`KeyboardEvent.key`) : soit une touche nommée (« Enter », « ArrowUp »),
//! soit le caractère obtenu avec la disposition du *contrôleur*. Un caractère
//! est écrit tel quel, quelle que soit la disposition de l'hôte ; avec Ctrl,
//! Alt, Windows ou Commande, c'est un raccourci, et on presse la touche qui
//! porte ce caractère dans la disposition de l'hôte.
//!
//! Aucun des deux systèmes ne répète une touche simulée restée enfoncée :
//! c'est à l'appelant de la presser de nouveau (`repeat`).

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "android")]
pub use android::{Held, Injector};
#[cfg(target_os = "macos")]
pub use macos::{Held, Injector};
#[cfg(windows)]
pub use windows::{Held, Injector};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

/// Le caractère d'un `KeyboardEvent.key`, s'il en contient un seul.
/// Verrouillage majuscules, AltGr et touches mortes (« CapsLock »,
/// « AltGraph », « Dead ») n'en sont pas : le caractère final est transmis
/// tel quel par la touche suivante.
fn single_char(key: &str) -> Option<char> {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() => Some(c),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::single_char;

    #[test]
    fn characters() {
        assert_eq!(single_char("é"), Some('é'));
        assert_eq!(single_char("@"), Some('@'));
        assert_eq!(single_char("Dead"), None);
        assert_eq!(single_char("AltGraph"), None);
        assert_eq!(single_char(""), None);
        assert_eq!(single_char("\u{8}"), None);
    }
}
