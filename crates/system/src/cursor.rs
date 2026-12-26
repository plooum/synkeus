//! Curseur de la souris : position et forme, pour les montrer au contrôleur
//! (la capture d'écran ne contient pas le curseur).
//!
//! * Linux (X11) : extension XFixes, position et image en une requête.
//! * Windows : `GetCursorInfo`, image relue seulement quand le curseur change.
//! * macOS : position par Quartz, image par AppKit (`currentSystemCursor`),
//!   relue sur le fil principal.

use std::sync::Arc;

/// Les formes plus grandes (curseurs géants d'accessibilité) sont ignorées :
/// le contrôleur garde alors une flèche.
const MAX_SIDE: u32 = 256;

/// Forme du curseur, en RGBA non prémultiplié.
#[derive(Debug, PartialEq, Eq)]
pub struct Shape {
    /// Empreinte de l'image : une même forme garde le même identifiant.
    pub id: u32,
    pub width: u32,
    pub height: u32,
    /// Point actif (pointe de la flèche…) dans l'image.
    pub hot_x: u32,
    pub hot_y: u32,
    pub rgba: Vec<u8>,
}

impl Shape {
    fn new(width: u32, height: u32, hot_x: u32, hot_y: u32, rgba: Vec<u8>) -> Option<Self> {
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return None;
        }
        if rgba.len() != (width * height * 4) as usize {
            return None;
        }
        // FNV-1a : rapide, suffisant pour reconnaître une forme déjà envoyée.
        let mut hash: u32 = 0x811c_9dc5;
        for byte in [width, height, hot_x, hot_y]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .chain(rgba.iter().copied())
        {
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
        Some(Self {
            id: hash.max(1),
            width,
            height,
            hot_x: hot_x.min(width - 1),
            hot_y: hot_y.min(height - 1),
            rgba,
        })
    }
}

/// Pixel prémultiplié (rouge, vert, bleu, alpha) ramené à ses vraies couleurs.
#[cfg_attr(windows, allow(dead_code))]
fn unpremultiply([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let channel = |c: u8| -> u8 {
        if a == 0 {
            0
        } else {
            ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
        }
    };
    [channel(r), channel(g), channel(b), a]
}

/// État du curseur, en coordonnées de l'écran (celles de la souris).
#[derive(Debug, Clone)]
pub struct State {
    pub x: i32,
    pub y: i32,
    /// Faux quand une application a masqué le curseur.
    pub visible: bool,
    /// Forme actuelle, si elle a pu être lue.
    pub shape: Option<Arc<Shape>>,
}

/// Observe le curseur. `None` si le système ne le permet pas.
pub struct Watcher(imp::Watcher);

impl Watcher {
    pub fn new() -> Option<Self> {
        imp::Watcher::new().map(Self)
    }

    /// Position et forme actuelles (la forme n'est relue que si elle change).
    pub fn poll(&mut self) -> Option<State> {
        self.0.poll()
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::sync::Arc;

    use x11rb::protocol::xfixes::ConnectionExt;
    use x11rb::rust_connection::RustConnection;

    use super::{Shape, State, unpremultiply};

    pub struct Watcher {
        conn: RustConnection,
        serial: Option<u32>,
        shape: Option<Arc<Shape>>,
    }

    impl Watcher {
        pub fn new() -> Option<Self> {
            let (conn, _) = x11rb::connect(None).ok()?;
            conn.xfixes_query_version(4, 0).ok()?.reply().ok()?;
            Some(Self {
                conn,
                serial: None,
                shape: None,
            })
        }

        pub fn poll(&mut self) -> Option<State> {
            let reply = self.conn.xfixes_get_cursor_image().ok()?.reply().ok()?;
            if self.serial != Some(reply.cursor_serial) {
                self.serial = Some(reply.cursor_serial);
                // XFixes donne de l'ARGB prémultiplié.
                let rgba = reply
                    .cursor_image
                    .iter()
                    .flat_map(|&p| unpremultiply([(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]))
                    .collect();
                self.shape = Shape::new(
                    reply.width.into(),
                    reply.height.into(),
                    reply.xhot.into(),
                    reply.yhot.into(),
                    rgba,
                )
                .map(Arc::new);
            }
            Some(State {
                x: reply.x.into(),
                y: reply.y.into(),
                visible: true,
                shape: self.shape.clone(),
            })
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::sync::Arc;

    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW,
        HBITMAP, HDC, ReleaseDC,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, GetCursorInfo, GetIconInfo, HCURSOR, ICONINFO,
    };

    use super::{Shape, State};

    pub struct Watcher {
        handle: HCURSOR,
        shape: Option<Arc<Shape>>,
    }

    // Le handle n'est qu'un identifiant du curseur courant, jamais libéré ici.
    unsafe impl Send for Watcher {}

    impl Watcher {
        pub fn new() -> Option<Self> {
            Some(Self {
                handle: std::ptr::null_mut(),
                shape: None,
            })
        }

        pub fn poll(&mut self) -> Option<State> {
            // SAFETY : structure initialisée à zéro avec sa taille, comme
            // l'exige GetCursorInfo.
            let info = unsafe {
                let mut info: CURSORINFO = std::mem::zeroed();
                info.cbSize = size_of::<CURSORINFO>() as u32;
                if GetCursorInfo(&mut info) == 0 {
                    return None;
                }
                info
            };
            let visible = info.flags & CURSOR_SHOWING != 0 && !info.hCursor.is_null();
            if visible && info.hCursor != self.handle {
                self.handle = info.hCursor;
                // SAFETY : handle de curseur valide fourni par le système.
                self.shape = unsafe { read_shape(info.hCursor) }.map(Arc::new);
            }
            Some(State {
                x: info.ptScreenPos.x,
                y: info.ptScreenPos.y,
                visible,
                shape: self.shape.clone(),
            })
        }
    }

    /// Lit l'image d'un curseur (couleur avec alpha, couleur avec masque, ou
    /// monochrome ET/OU exclusif).
    unsafe fn read_shape(cursor: HCURSOR) -> Option<Shape> {
        // SAFETY : appels GDI sur des objets créés par GetIconInfo, libérés
        // avant de rendre la main.
        unsafe {
            let mut icon: ICONINFO = std::mem::zeroed();
            if GetIconInfo(cursor, &mut icon) == 0 {
                return None;
            }
            let hdc = GetDC(std::ptr::null_mut());
            let shape = convert(hdc, &icon);
            ReleaseDC(std::ptr::null_mut(), hdc);
            if !icon.hbmColor.is_null() {
                DeleteObject(icon.hbmColor);
            }
            if !icon.hbmMask.is_null() {
                DeleteObject(icon.hbmMask);
            }
            shape
        }
    }

    unsafe fn convert(hdc: HDC, icon: &ICONINFO) -> Option<Shape> {
        // SAFETY : voir read_shape.
        unsafe {
            let (mw, mh, mask) = bits(hdc, icon.hbmMask)?;
            let (hot_x, hot_y) = (icon.xHotspot, icon.yHotspot);
            if !icon.hbmColor.is_null() {
                let (w, h, color) = bits(hdc, icon.hbmColor)?;
                let pixels = color.as_chunks::<4>().0;
                let has_alpha = pixels.iter().any(|p| p[3] != 0);
                let mut rgba = Vec::with_capacity(color.len());
                for (i, p) in pixels.iter().enumerate() {
                    // Masque ET : blanc = transparent.
                    let transparent = mw == w && mask.get(i * 4).is_some_and(|&m| m != 0);
                    let alpha = if has_alpha {
                        p[3]
                    } else if transparent {
                        0
                    } else {
                        255
                    };
                    rgba.extend_from_slice(&[p[2], p[1], p[0], alpha]);
                }
                Shape::new(w, h, hot_x, hot_y, rgba)
            } else {
                // Monochrome : masque ET en haut, OU exclusif en bas.
                let h = mh / 2;
                let row = (mw * 4) as usize;
                let mut rgba = Vec::with_capacity((mw * h * 4) as usize);
                for y in 0..h as usize {
                    for x in 0..mw as usize {
                        let and = mask[y * row + x * 4] != 0;
                        let xor = mask[(y + h as usize) * row + x * 4] != 0;
                        rgba.extend_from_slice(match (and, xor) {
                            (false, false) => &[0, 0, 0, 255],
                            (false, true) => &[255, 255, 255, 255],
                            (true, false) => &[0, 0, 0, 0],
                            // Inversion de l'écran : rendue en noir.
                            (true, true) => &[0, 0, 0, 255],
                        });
                    }
                }
                Shape::new(mw, h, hot_x, hot_y, rgba)
            }
        }
    }

    /// Pixels d'un bitmap en BGRA 32 bits, de haut en bas.
    unsafe fn bits(hdc: HDC, bitmap: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
        // SAFETY : voir read_shape ; tampons dimensionnés d'après GetObjectW.
        unsafe {
            if bitmap.is_null() {
                return None;
            }
            let mut bm: BITMAP = std::mem::zeroed();
            if GetObjectW(
                bitmap,
                size_of::<BITMAP>() as i32,
                &mut bm as *mut BITMAP as *mut c_void,
            ) == 0
            {
                return None;
            }
            let (w, h) = (u32::try_from(bm.bmWidth).ok()?, u32::try_from(bm.bmHeight).ok()?);
            if w == 0 || h == 0 || w > 1024 || h > 1024 {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut buf = vec![0u8; (w * h * 4) as usize];
            let lines = GetDIBits(
                hdc,
                bitmap,
                0,
                h,
                buf.as_mut_ptr() as *mut c_void,
                &mut info,
                DIB_RGB_COLORS,
            );
            (lines != 0).then_some((w, h, buf))
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use objc2_app_kit::{NSCursor, NSScreen};
    use objc2_core_graphics::CGEvent;
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    use super::{Shape, State, unpremultiply};
    use crate::macos::{draw, on_main_later};

    /// Délai entre deux lectures de la forme.
    const REFRESH: Duration = Duration::from_millis(80);

    pub struct Watcher {
        /// Dernière forme lue par le fil principal.
        shape: Arc<Mutex<Option<Arc<Shape>>>>,
        asked: Option<Instant>,
    }

    impl Watcher {
        pub fn new() -> Option<Self> {
            Some(Self {
                shape: Arc::default(),
                asked: None,
            })
        }

        pub fn poll(&mut self) -> Option<State> {
            if self.asked.is_none_or(|t| t.elapsed() >= REFRESH) {
                self.asked = Some(Instant::now());
                // Demande précédente encore en attente (fil principal occupé) :
                // ne pas les empiler.
                if Arc::strong_count(&self.shape) == 1 {
                    let slot = self.shape.clone();
                    on_main_later(move |mtm| {
                        let scale = NSScreen::screens(mtm)
                            .firstObject()
                            .map_or(1.0, |s| s.backingScaleFactor());
                        let shape = read_shape(scale);
                        let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
                        if slot.as_deref() != shape.as_ref() {
                            *slot = shape.map(Arc::new);
                        }
                    });
                }
            }
            let at = CGEvent::location(CGEvent::new(None).as_deref());
            Some(State {
                x: at.x.floor() as i32,
                y: at.y.floor() as i32,
                visible: true,
                shape: self.shape.lock().unwrap_or_else(PoisonError::into_inner).clone(),
            })
        }
    }

    /// Image du curseur, en pixels de l'écran principal : la capture est à
    /// la même échelle.
    fn read_shape(scale: f64) -> Option<Shape> {
        // Déconseillé depuis macOS 14 au profit d'une capture qui contient
        // le curseur ; ici, il est transmis à part.
        #[allow(deprecated)]
        let Some(cursor) = NSCursor::currentSystemCursor() else {
            tracing::debug!("macOS ne donne pas le curseur actuel");
            return None;
        };
        let image = cursor.image();
        let (size, hot) = (image.size(), cursor.hotSpot());
        let (w, h) = ((size.width * scale).round(), (size.height * scale).round());
        if !(1.0..=f64::from(super::MAX_SIDE)).contains(&w) || !(1.0..=f64::from(super::MAX_SIDE)).contains(&h) {
            tracing::debug!("curseur de taille imprévue : {w} × {h}");
            return None;
        }
        let rect = NSRect::new(NSPoint::ZERO, NSSize::new(w, h));
        let (_, pixels) = draw(w as usize, h as usize, || image.drawInRect(rect))?;
        let rgba = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&p| unpremultiply(p))
            .collect();
        Shape::new(
            w as u32,
            h as u32,
            (hot.x * scale).round().max(0.0) as u32,
            (hot.y * scale).round().max(0.0) as u32,
            rgba,
        )
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod imp {
    use super::State;

    pub struct Watcher;

    impl Watcher {
        pub fn new() -> Option<Self> {
            None
        }

        pub fn poll(&mut self) -> Option<State> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Shape, unpremultiply};

    #[test]
    fn premultiplied_colors() {
        assert_eq!(unpremultiply([0x10, 0x20, 0x30, 0xff]), [0x10, 0x20, 0x30, 0xff]);
        assert_eq!(unpremultiply([0x40, 0, 0, 0x80]), [0x80, 0, 0, 0x80]);
        assert_eq!(unpremultiply([0, 0, 0, 0]), [0, 0, 0, 0]);
    }

    #[test]
    fn shape_identity() {
        let a = Shape::new(2, 1, 0, 0, vec![1; 8]).unwrap();
        let b = Shape::new(2, 1, 0, 0, vec![1; 8]).unwrap();
        let c = Shape::new(2, 1, 1, 0, vec![1; 8]).unwrap();
        assert_eq!(a.id, b.id);
        assert_ne!(a.id, c.id);
        assert!(Shape::new(2, 1, 0, 0, vec![1; 4]).is_none(), "taille incohérente");
        assert!(Shape::new(300, 1, 0, 0, vec![1; 1200]).is_none(), "trop grande");
    }
}
