//! Flèche d'un contrôleur sous macOS : fenêtres AppKit transparentes,
//! créées et déplacées sur le fil principal.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSBezierPath, NSColor, NSFont, NSFontAttributeName, NSForegroundColorAttributeName, NSImage,
    NSImageView, NSScreen, NSScreenSaverWindowLevel, NSStringDrawing, NSWindow, NSWindowCollectionBehavior,
    NSWindowSharingType, NSWindowStyleMask,
};
use objc2_core_graphics::CGEvent;
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

use super::{AROUND_CURSOR, ARROW, DARK, FLASH, LABEL_AT, OUTLINE, SIDE, label_place, text_color};
use crate::macos::{draw, on_main_later};

type Rgb = (u8, u8, u8);

thread_local! {
    /// Flèches affichées, sur le fil principal.
    static ARROWS: RefCell<HashMap<u64, Arrow>> = RefCell::default();
}

struct Arrow {
    window: Retained<NSWindow>,
    normal: Retained<NSImage>,
    flash: Retained<NSImage>,
    view: Retained<NSImageView>,
    label: Option<(Retained<NSWindow>, NSSize)>,
}

/// Télécommande de la flèche `0`, dont les fenêtres vivent sur le fil principal.
pub struct Marker(u64);

fn color((r, g, b): Rgb) -> Retained<NSColor> {
    let c = |v: u8| f64::from(v) / 255.0;
    NSColor::colorWithDeviceRed_green_blue_alpha(c(r), c(g), c(b), 1.0)
}

/// Image de `size` points, dessinée au double pour les écrans Retina.
/// `paint` dessine en points, origine en bas à gauche.
fn picture(size: NSSize, paint: impl FnOnce()) -> Option<Retained<NSImage>> {
    const DENSITY: f64 = 2.0;
    let (rep, _) = draw(
        (size.width * DENSITY).ceil() as usize,
        (size.height * DENSITY).ceil() as usize,
        || {
            let zoom = objc2_foundation::NSAffineTransform::transform();
            zoom.scaleBy(DENSITY);
            objc2_app_kit::NSAffineTransformNSAppKitAdditions::concat(&*zoom);
            paint();
        },
    )?;
    rep.setSize(size);
    let image = NSImage::initWithSize(NSImage::alloc(), size);
    image.addRepresentation(&rep);
    Some(image)
}

fn arrow_picture(fill: Rgb) -> Option<Retained<NSImage>> {
    let side = SIDE * AROUND_CURSOR;
    picture(NSSize::new(side, side), || {
        let path = NSBezierPath::bezierPath();
        for (i, (x, y)) in ARROW.into_iter().enumerate() {
            let p = NSPoint::new(x * AROUND_CURSOR, side - y * AROUND_CURSOR);
            if i == 0 {
                path.moveToPoint(p);
            } else {
                path.lineToPoint(p);
            }
        }
        path.closePath();
        path.setLineWidth(2.0 * OUTLINE);
        color(DARK).setStroke();
        path.stroke();
        color(fill).setFill();
        path.fill();
    })
}

fn label_picture(name: &str, fill: Rgb) -> Option<(Retained<NSImage>, NSSize)> {
    let text = NSString::from_str(name);
    let font = NSFont::boldSystemFontOfSize(12.0);
    let ink = color(text_color(fill));
    // SAFETY : clés d'AppKit, avec les types qu'elles attendent.
    let attributes: Retained<NSDictionary<NSString, AnyObject>> = unsafe {
        NSDictionary::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[&*font as &AnyObject, &*ink as &AnyObject],
        )
    };
    // SAFETY : attributs valides (ci-dessus).
    let extent = unsafe { text.sizeWithAttributes(Some(&attributes)) };
    let size = NSSize::new((extent.width + 14.0).ceil(), (extent.height + 4.0).ceil());
    let image = picture(size, || {
        let pill = |inset: f64| {
            let rect = NSRect::new(
                NSPoint::new(inset, inset),
                NSSize::new(size.width - 2.0 * inset, size.height - 2.0 * inset),
            );
            let radius = rect.size.height / 2.0;
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, radius, radius).fill();
        };
        color(DARK).setFill();
        pill(0.0);
        color(fill).setFill();
        pill(1.0);
        // SAFETY : attributs valides (ci-dessus).
        unsafe { text.drawAtPoint_withAttributes(NSPoint::new(7.0, 2.0), Some(&attributes)) };
    })?;
    Some((image, size))
}

/// Fenêtre transparente au premier plan, que les clics traversent.
fn overlay(mtm: MainThreadMarker, image: &NSImage, size: NSSize) -> (Retained<NSWindow>, Retained<NSImageView>) {
    // SAFETY : la fenêtre n'est jamais fermée par AppKit (`close` la
    // libérerait une fois de trop) : `setReleasedWhenClosed(false)`.
    let window = unsafe {
        let w = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::ZERO, size),
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        );
        w.setReleasedWhenClosed(false);
        w
    };
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(false);
    window.setIgnoresMouseEvents(true);
    window.setLevel(NSScreenSaverWindowLevel);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    // Visible aussi sur l'écran de connexion (service système).
    window.setCanBecomeVisibleWithoutLogin(true);
    // Absente de la capture : les contrôleurs voient déjà les pointeurs des autres.
    window.setSharingType(NSWindowSharingType::None);
    let view = NSImageView::imageViewWithImage(image, mtm);
    window.setContentView(Some(&view));
    (window, view)
}

impl Arrow {
    fn new(mtm: MainThreadMarker, fill: Rgb, name: &str) -> Option<Self> {
        let side = SIDE * AROUND_CURSOR;
        let (normal, flash) = (arrow_picture(fill)?, arrow_picture(FLASH)?);
        let (window, view) = overlay(mtm, &normal, NSSize::new(side, side));
        let label = (!name.is_empty())
            .then(|| label_picture(name, fill))
            .flatten()
            .map(|(image, size)| (overlay(mtm, &image, size).0, size));
        Some(Self {
            window,
            normal,
            flash,
            view,
            label,
        })
    }

    fn show_at(&self, mtm: MainThreadMarker, x: i32, y: i32) {
        // AppKit compte depuis le bas de l'écran principal, Quartz depuis
        // son coin haut gauche.
        let screens = NSScreen::screens(mtm);
        let Some(base) = screens.firstObject().map(|s| s.frame().size.height) else {
            return;
        };
        let place = |window: &NSWindow, left: f64, top: f64| {
            window.setFrameTopLeftPoint(NSPoint::new(left, base - top));
            window.orderFrontRegardless();
        };
        let (fx, fy) = (f64::from(x), f64::from(y));
        let tip = ARROW[0].0 * AROUND_CURSOR;
        place(&self.window, fx - tip, fy - tip);
        if let Some((window, size)) = &self.label {
            let end = screens
                .iter()
                .map(|s| s.frame())
                .map(|f| (f.origin.x, base - f.origin.y - f.size.height, f.size))
                .find(|(left, top, s)| (*left..left + s.width).contains(&fx) && (*top..top + s.height).contains(&fy))
                .map_or((i32::MAX, i32::MAX), |(left, top, s)| {
                    ((left + s.width) as i32, (top + s.height) as i32)
                });
            let offset = |v: f64| (v * AROUND_CURSOR).round() as i32;
            let (left, top) = label_place(
                (x, y),
                (offset(LABEL_AT.0), offset(LABEL_AT.1)),
                (size.width as i32, size.height as i32),
                end,
            );
            place(window, f64::from(left), f64::from(top));
        }
    }

    fn hide(&self) {
        self.window.orderOut(None);
        if let Some((window, _)) = &self.label {
            window.orderOut(None);
        }
    }
}

pub fn diagnostic() -> Result<String, String> {
    let arrows = crate::macos::on_main(|_| {
        ARROWS.with_borrow(|a| {
            a.values()
                .map(|a| {
                    let f = a.window.frame();
                    (a.window.isVisible(), f.origin.x, f.origin.y, f.size.width)
                })
                .collect::<Vec<_>>()
        })
    })
    .ok_or("le fil principal ne répond pas")?;
    if arrows.iter().any(|(visible, ..)| *visible) {
        Ok(format!("{arrows:?}"))
    } else {
        Err(format!("aucune flèche visible : {arrows:?}"))
    }
}

impl Marker {
    pub fn new(color: Rgb, name: &str) -> Option<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = name.to_string();
        on_main_later(move |mtm| match Arrow::new(mtm, color, &name) {
            Some(arrow) => drop(ARROWS.with_borrow_mut(|a| a.insert(id, arrow))),
            None => tracing::warn!("flèche du contrôleur : dessin impossible"),
        });
        Some(Self(id))
    }

    fn with(&self, work: impl FnOnce(MainThreadMarker, &Arrow) + Send + 'static) {
        let id = self.0;
        on_main_later(move |mtm| {
            ARROWS.with_borrow(|a| {
                if let Some(arrow) = a.get(&id) {
                    work(mtm, arrow);
                }
            });
        });
    }

    pub fn show_at(&mut self, x: i32, y: i32) {
        self.with(move |mtm, a| a.show_at(mtm, x, y));
    }

    pub fn set_hides_cursor(&mut self, _hides: bool) {}

    pub fn hide(&mut self) {
        self.with(|_, a| a.hide());
    }

    pub fn set_flash(&mut self, flash: bool) {
        self.with(move |_, a| a.view.setImage(Some(if flash { &a.flash } else { &a.normal })));
    }

    pub fn tick(&mut self) {}

    pub fn pointer(&self) -> Option<(i32, i32)> {
        let at = CGEvent::location(CGEvent::new(None).as_deref());
        Some((at.x.floor() as i32, at.y.floor() as i32))
    }
}

impl Drop for Marker {
    fn drop(&mut self) {
        let id = self.0;
        on_main_later(move |_| {
            if let Some(arrow) = ARROWS.with_borrow_mut(|a| a.remove(&id)) {
                arrow.hide();
            }
        });
    }
}
