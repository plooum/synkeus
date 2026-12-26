//! Flèche d'un contrôleur sous Windows : fenêtres superposées
//! (`UpdateLayeredWindow`), avec transparence par pixel.

use std::sync::Once;

use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, FF_DONTCARE, FW_SEMIBOLD, GdiFlush, GetMonitorInfoW, GetTextExtentPoint32W, HBITMAP, HDC,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT, TextOutW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, HWND_TOPMOST, MSG, PM_REMOVE,
    PeekMessageW, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use super::{AROUND_CURSOR, ARROW, DARK, FLASH, LABEL_AT, Place, SIDE, label_place, locate, text_color};

type Rgb = (u8, u8, u8);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Image BGRA prémultipliée, de haut en bas.
struct Picture {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
}

impl Picture {
    fn new(width: i32, height: i32, color: impl Fn(i32, i32) -> (Rgb, f64)) -> Self {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let ((r, g, b), alpha) = color(x, y);
                let premultiplied = |c: u8| (f64::from(c) * alpha).round() as u8;
                pixels.extend([
                    premultiplied(b),
                    premultiplied(g),
                    premultiplied(r),
                    (alpha * 255.0).round() as u8,
                ]);
            }
        }
        Self { width, height, pixels }
    }
}

/// La flèche, aux bords lissés (4 × 4 échantillons par pixel).
fn arrow(scale: f64, fill: Rgb) -> Picture {
    const N: i32 = 4;
    let side = (SIDE * scale).ceil() as i32;
    Picture::new(side, side, |x, y| {
        let (mut inside, mut outline) = (0, 0);
        for i in 0..N * N {
            let at = |v: i32, k: i32| (f64::from(v) + (f64::from(k) + 0.5) / f64::from(N)) / scale;
            match locate((at(x, i % N), at(y, i / N))) {
                Place::Inside => inside += 1,
                Place::Outline => outline += 1,
                Place::Outside => {}
            }
        }
        let covered = inside + outline;
        if covered == 0 {
            return (DARK, 0.0);
        }
        (
            mix(DARK, fill, f64::from(inside) / f64::from(covered)),
            f64::from(covered) / f64::from(N * N),
        )
    })
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let m = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// Étiquette du nom : pastille à la couleur du contrôleur, liseré sombre.
fn label(name: &str, dpi: f64, fill: Rgb) -> Option<Picture> {
    let text = wide(name);
    let text = &text[..text.len() - 1];
    let pad = ((7.0 * dpi).round() as i32, (2.0 * dpi).round() as i32);
    // SAFETY : objets GDI créés ici, désélectionnés puis libérés avant de
    // rendre la main ; pixels lus dans les limites de l'image.
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let font = CreateFontW(
            -(12.0 * dpi).round() as i32,
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            FF_DONTCARE as u32,
            wide("Segoe UI").as_ptr(),
        );
        let old_font = SelectObject(dc, font);
        let mut size: SIZE = std::mem::zeroed();
        GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
        let (width, height) = (size.cx + 2 * pad.0, size.cy + 2 * pad.1);
        // Le texte, blanc sur noir : son intensité donne sa couverture.
        let picture = (size.cx > 0)
            .then(|| dib(dc, width, height))
            .flatten()
            .map(|(bitmap, bits)| {
                let old = SelectObject(dc, bitmap);
                SetBkMode(dc, TRANSPARENT as _);
                SetTextColor(dc, 0x00ff_ffff);
                TextOutW(dc, pad.0, pad.1, text.as_ptr(), text.len() as i32);
                GdiFlush();
                let coverage = std::slice::from_raw_parts(bits, (width * height * 4) as usize);
                let radius = f64::from(height) / 2.0;
                let picture = Picture::new(width, height, |x, y| {
                    // Distance au bord de la pastille (négative dedans).
                    let (cx, cy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                    let nearest = cx.clamp(radius, (f64::from(width) - radius).max(radius));
                    let distance = (cx - nearest).hypot(cy - radius) - radius;
                    let border = (distance + 1.0 + dpi.max(1.0) - 0.5).clamp(0.0, 1.0);
                    let ink = f64::from(coverage[((y * width + x) * 4 + 1) as usize]) / 255.0;
                    (
                        mix(mix(fill, text_color(fill), ink), DARK, border),
                        (0.5 - distance).clamp(0.0, 1.0),
                    )
                });
                SelectObject(dc, old);
                DeleteObject(bitmap);
                picture
            });
        SelectObject(dc, old_font);
        DeleteObject(font);
        DeleteDC(dc);
        picture
    }
}

/// Image 32 bits en mémoire, de haut en bas, et l'adresse de ses pixels.
unsafe fn dib(dc: HDC, width: i32, height: i32) -> Option<(HBITMAP, *mut u8)> {
    // SAFETY : structure complète ; l'adresse est valide tant que l'image vit.
    unsafe {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        (!bitmap.is_null() && !bits.is_null()).then_some((bitmap, bits.cast()))
    }
}

/// Fenêtre transparente au premier plan, que les clics traversent.
struct Layer {
    window: HWND,
    size: (i32, i32),
}

impl Layer {
    fn new(picture: &Picture) -> Option<Self> {
        static CLASS: Once = Once::new();
        let class = wide("SynkeusPointeur");
        // SAFETY : classe et fenêtre créées avec des chaînes vivantes pendant
        // les appels ; la fenêtre appartient à ce fil.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            CLASS.call_once(|| {
                let mut c: WNDCLASSW = std::mem::zeroed();
                c.lpfnWndProc = Some(DefWindowProcW);
                c.hInstance = instance;
                c.lpszClassName = class.as_ptr();
                RegisterClassW(&c);
            });
            let window = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                0,
                0,
                picture.width,
                picture.height,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if window.is_null() {
                return None;
            }
            // Absente de la capture : les contrôleurs voient déjà les
            // pointeurs des autres. Sans effet avant Windows 10 2004.
            SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
            let layer = Self {
                window,
                size: (picture.width, picture.height),
            };
            layer.paint(picture).then_some(layer)
        }
    }

    fn paint(&self, picture: &Picture) -> bool {
        // SAFETY : objets GDI libérés avant de rendre la main ; copie dans
        // les limites de l'image, de même taille.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let done = dib(dc, picture.width, picture.height).is_some_and(|(bitmap, bits)| {
                std::ptr::copy_nonoverlapping(picture.pixels.as_ptr(), bits, picture.pixels.len());
                let old = SelectObject(dc, bitmap);
                let size = SIZE {
                    cx: picture.width,
                    cy: picture.height,
                };
                let origin = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let ok = UpdateLayeredWindow(
                    self.window,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    &size,
                    dc,
                    &origin,
                    0,
                    &blend,
                    ULW_ALPHA,
                );
                SelectObject(dc, old);
                DeleteObject(bitmap);
                ok != 0
            });
            DeleteDC(dc);
            done
        }
    }

    fn show_at(&self, (x, y): (i32, i32)) {
        // SAFETY : fenêtre de ce fil.
        unsafe {
            SetWindowPos(
                self.window,
                HWND_TOPMOST,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    fn hide(&self) {
        // SAFETY : fenêtre de ce fil.
        unsafe { ShowWindow(self.window, SW_HIDE) };
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        // SAFETY : fenêtre de ce fil, détruite une seule fois.
        unsafe { DestroyWindow(self.window) };
    }
}

pub struct Marker {
    arrow: Layer,
    normal: Picture,
    flash: Picture,
    label: Option<Layer>,
    /// Pointe dans la fenêtre, et étiquette par rapport à la pointe.
    tip: i32,
    label_at: (i32, i32),
    flashing: bool,
}

impl Marker {
    pub fn new(color: Rgb, name: &str) -> Option<Self> {
        // Coordonnées en pixels réels, comme la capture et la souris.
        crate::windows::thread_dpi_aware();
        // SAFETY : fonction sans paramètre.
        let dpi = f64::from(unsafe { GetDpiForSystem() }).max(96.0) / 96.0;
        let scale = dpi * AROUND_CURSOR;
        let normal = arrow(scale, color);
        let layer = Layer::new(&normal);
        let Some(arrow_layer) = layer else {
            tracing::info!(
                "curseur du contrôleur non affiché : {}",
                std::io::Error::last_os_error()
            );
            return None;
        };
        let label = (!name.is_empty())
            .then(|| label(name, dpi, color))
            .flatten()
            .and_then(|p| Layer::new(&p));
        Some(Self {
            arrow: arrow_layer,
            normal,
            flash: arrow(scale, FLASH),
            label,
            tip: (ARROW[0].0 * scale).round() as i32,
            label_at: ((LABEL_AT.0 * scale).round() as i32, (LABEL_AT.1 * scale).round() as i32),
            flashing: false,
        })
    }

    pub fn show_at(&mut self, x: i32, y: i32) {
        self.arrow.show_at((x - self.tip, y - self.tip));
        if let Some(label) = &self.label {
            label.show_at(label_place((x, y), self.label_at, label.size, monitor_end(x, y)));
        }
        self.tick();
    }

    pub fn set_hides_cursor(&mut self, _hides: bool) {}

    pub fn hide(&mut self) {
        self.arrow.hide();
        if let Some(label) = &self.label {
            label.hide();
        }
    }

    pub fn set_flash(&mut self, flash: bool) {
        if flash != self.flashing {
            self.flashing = flash;
            self.arrow.paint(if flash { &self.flash } else { &self.normal });
        }
    }

    /// Traite les messages des fenêtres de ce fil : sans cela, un programme
    /// qui s'adresse à toutes les fenêtres attendrait leur réponse.
    pub fn tick(&mut self) {
        // SAFETY : structure écrite par PeekMessageW avant d'être lue.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
    }

    pub fn pointer(&self) -> Option<(i32, i32)> {
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY : structure valide, écrite par l'appel.
        (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
    }
}

/// Coin bas droit de l'écran qui contient ce point.
fn monitor_end(x: i32, y: i32) -> (i32, i32) {
    // SAFETY : structure initialisée avec sa taille.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return (i32::MAX, i32::MAX);
        }
        (info.rcMonitor.right, info.rcMonitor.bottom)
    }
}
