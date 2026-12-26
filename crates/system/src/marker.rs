//! Curseur d'un contrôleur, affiché sur l'écran de l'hôte : une flèche à sa
//! couleur, avec son nom dessous, qui montre à la personne assise devant
//! l'ordinateur où pointe celui qui a pris la main (plusieurs flèches s'il y
//! a plusieurs contrôleurs).
//!
//! * Linux (X11) : petite fenêtre hors gestionnaire de fenêtres (comme un
//!   menu ou une infobulle), découpée à la forme de la flèche et traversée
//!   par les clics (extension Shape) ; elle n'a besoin ni de compositeur ni
//!   de toolkit graphique. Le curseur système peut être masqué (XFixes) tant
//!   que la flèche est affichée : celle du contrôleur qui tient le pointeur ;
//!   le serveur X le réaffiche de lui-même si la connexion se ferme, un
//!   plantage ne le laisse donc jamais invisible. Le nom est une seconde
//!   fenêtre du même genre, en police X du serveur (« fixed », Unicode).
//! * Windows et macOS : petites fenêtres transparentes au premier plan, que
//!   les clics traversent et que la capture d'écran ne montre pas. Le curseur
//!   système ne peut pas y être masqué sans risque : la flèche, plus grande,
//!   l'entoure.

// Chaque système n'utilise qu'une partie des outils de dessin.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

/// Flèche, en pixels à l'échelle 1 ; la pointe est le premier point. La marge
/// de 2 pixels laisse la place au liseré.
const ARROW: [(f64, f64); 7] = [
    (2.0, 2.0),
    (2.0, 22.8),
    (7.2, 18.2),
    (10.8, 26.7),
    (14.1, 25.4),
    (10.6, 17.1),
    (17.0, 17.1),
];
/// Demi-épaisseur du liseré sombre autour de la flèche.
const OUTLINE: f64 = 1.3;
/// Côté de la fenêtre à l'échelle 1.
const SIDE: f64 = 30.0;

const DARK: (u8, u8, u8) = (0x1a, 0x1a, 0x1a);
const FLASH: (u8, u8, u8) = (0xff, 0xff, 0xff);
/// Position de l'étiquette du nom par rapport à la pointe, à l'échelle 1.
const LABEL_AT: (f64, f64) = (14.0, 20.0);
/// Au plus ce nombre de caractères dans l'étiquette.
const LABEL_MAX: usize = 32;

/// Texte de l'étiquette : sans caractères de contrôle, abrégé s'il est long.
fn label_text(name: &str) -> String {
    let clean: String = name.trim().chars().filter(|c| !c.is_control()).collect();
    if clean.chars().count() > LABEL_MAX {
        clean.chars().take(LABEL_MAX - 1).chain(['…']).collect()
    } else {
        clean
    }
}

/// Texte sombre sur les couleurs claires, blanc sinon.
fn text_color((r, g, b): (u8, u8, u8)) -> (u8, u8, u8) {
    let luma = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
    if luma > 170.0 { DARK } else { FLASH }
}

/// Lignes (x, y, largeur) d'un rectangle `w` × `h` aux coins arrondis de rayon `r`.
fn rounded_rows(w: i32, h: i32, r: f64) -> Vec<(i32, i32, i32)> {
    (0..h)
        .filter_map(|y| {
            let dy = (r - (f64::from(y) + 0.5))
                .max(f64::from(y) + 0.5 - (f64::from(h) - r))
                .max(0.0);
            let inset = if dy > 0.0 {
                (r - (r * r - dy * dy).max(0.0).sqrt()).round() as i32
            } else {
                0
            };
            (w - 2 * inset > 0).then_some((inset, y, w - 2 * inset))
        })
        .collect()
}

/// Flèche affichable ; disparaît (et rend le curseur système) quand elle est
/// détruite.
pub struct Marker(imp::Marker);

/// Pour les essais : les flèches existent-elles vraiment à l'écran ? Sous
/// macOS, elles sont créées à part, par le fil principal.
pub fn diagnostic() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    return imp::diagnostic();
    #[cfg(not(target_os = "macos"))]
    Ok("créée".into())
}

impl Marker {
    /// Flèche de couleur `color` (RVB), avec le nom `name` dessous (aucun
    /// s'il est vide). `None` si le système ne le permet pas (hors X11).
    pub fn new(color: (u8, u8, u8), name: &str) -> Option<Self> {
        imp::Marker::new(color, &label_text(name)).map(Self)
    }

    /// Affiche la flèche, la pointe en `x`, `y` (pixels de l'écran).
    pub fn show_at(&mut self, x: i32, y: i32) {
        self.0.show_at(x, y);
    }

    /// Masque (ou non) le curseur système tant que la flèche est affichée :
    /// pour la flèche du contrôleur qui a placé le pointeur.
    pub fn set_hides_cursor(&mut self, hides: bool) {
        self.0.set_hides_cursor(hides);
    }

    /// Cache la flèche et rend le curseur système.
    pub fn hide(&mut self) {
        self.0.hide();
    }

    /// Flèche claire (clic du contrôleur) ou normale.
    pub fn set_flash(&mut self, flash: bool) {
        self.0.set_flash(flash);
    }

    /// À appeler régulièrement (Windows : traite les messages de la fenêtre).
    pub fn tick(&mut self) {
        self.0.tick();
    }

    /// Position actuelle du pointeur, en pixels de l'écran.
    pub fn pointer(&self) -> Option<(i32, i32)> {
        self.0.pointer()
    }
}

/// Le point (pixels à l'échelle 1) est dans la flèche ou sur son liseré.
fn covers(p: (f64, f64)) -> bool {
    locate(p) != Place::Outside
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Outside,
    Outline,
    Inside,
}

fn locate((px, py): (f64, f64)) -> Place {
    let mut inside = false;
    let mut near = false;
    for i in 0..ARROW.len() {
        let (ax, ay) = ARROW[i];
        let (bx, by) = ARROW[(i + 1) % ARROW.len()];
        if (ay > py) != (by > py) && px < ax + (py - ay) * (bx - ax) / (by - ay) {
            inside = !inside;
        }
        // Distance au segment.
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        let (cx, cy) = (ax + t * dx - px, ay + t * dy - py);
        near |= cx * cx + cy * cy <= OUTLINE * OUTLINE;
    }
    if inside {
        Place::Inside
    } else if near {
        Place::Outline
    } else {
        Place::Outside
    }
}

/// Agrandissement de la flèche là où le curseur système reste visible.
#[cfg_attr(target_os = "linux", allow(dead_code))]
const AROUND_CURSOR: f64 = 1.7;

/// Place de l'étiquette (coin haut gauche) pour une pointe en `x`, `y` : sous
/// la flèche, ou de l'autre côté de la pointe près du bord droit ou du bas de
/// l'écran, dont le coin opposé est en `right`, `bottom`.
fn label_place(
    (x, y): (i32, i32),
    (dx, dy): (i32, i32),
    (width, height): (i32, i32),
    (right, bottom): (i32, i32),
) -> (i32, i32) {
    let flip = |tip: i32, offset: i32, size: i32, end: i32| {
        if tip + offset + size > end {
            tip - size - offset / 3
        } else {
            tip + offset
        }
    };
    (flip(x, dx, width, right), flip(y, dy, height, bottom))
}

#[cfg(target_os = "linux")]
mod imp {
    use x11rb::connection::Connection;
    use x11rb::protocol::shape::{self, ConnectionExt as _};
    use x11rb::protocol::xfixes::ConnectionExt as _;
    use x11rb::protocol::xproto::{
        ChangeGCAux, ChangeWindowAttributesAux, Char2b, ClipOrdering, ConfigureWindowAux, ConnectionExt as _,
        CoordMode, CreateGCAux, CreateWindowAux, Pixmap, Point, PolyShape, Rectangle, Screen, StackMode, Window,
        WindowClass,
    };
    use x11rb::rust_connection::RustConnection;

    use super::{ARROW, DARK, FLASH, LABEL_AT, SIDE, covers, label_place, rounded_rows, text_color};

    type Error = Box<dyn std::error::Error>;

    /// Polices essayées pour le nom, de la plus adaptée à la plus courante :
    /// « fixed » en gras, Unicode (paquet xfonts-base), plus grande sur un
    /// écran très dense.
    fn fonts(scale: f64) -> Vec<&'static str> {
        let mut list = Vec::new();
        if scale >= 2.0 {
            list.extend([
                "-misc-fixed-bold-r-normal--18-*-*-*-*-*-iso10646-1",
                "-misc-fixed-medium-r-normal--20-*-*-*-*-*-iso10646-1",
            ]);
        }
        list.extend([
            "-misc-fixed-bold-r-normal--13-*-*-*-*-*-iso10646-1",
            "-misc-fixed-medium-r-normal--13-*-*-*-*-*-iso10646-1",
            "fixed",
        ]);
        list
    }

    /// Le nom, sous la flèche.
    struct Label {
        window: Window,
        pixmap: Pixmap,
        width: i32,
        height: i32,
    }

    /// Fenêtre hors gestionnaire de fenêtres, découpée selon `rects`, que les
    /// clics traversent, peinte par `pixmap`.
    fn overlay_window(
        conn: &RustConnection,
        screen: &Screen,
        (width, height): (u16, u16),
        pixmap: Pixmap,
        border: u32,
        rects: &[Rectangle],
    ) -> Result<Window, Error> {
        let window = conn.generate_id()?;
        conn.create_window(
            screen.root_depth,
            window,
            screen.root,
            0,
            0,
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &CreateWindowAux::new()
                .override_redirect(1)
                .background_pixmap(pixmap)
                .border_pixel(border)
                .colormap(screen.default_colormap),
        )?;
        conn.shape_rectangles(
            shape::SO::SET,
            shape::SK::BOUNDING,
            ClipOrdering::UNSORTED,
            window,
            0,
            0,
            rects,
        )?;
        // Zone de saisie vide : les clics traversent.
        conn.shape_rectangles(
            shape::SO::SET,
            shape::SK::INPUT,
            ClipOrdering::UNSORTED,
            window,
            0,
            0,
            &[],
        )?;
        Ok(window)
    }

    fn rows_to_rects(rows: &[(i32, i32, i32)], (ox, oy): (i32, i32)) -> Vec<Rectangle> {
        rows.iter()
            .map(|&(x, y, w)| Rectangle {
                x: (x + ox) as i16,
                y: (y + oy) as i16,
                width: w as u16,
                height: 1,
            })
            .collect()
    }

    /// Étiquette du nom : pastille arrondie à la couleur du contrôleur, liseré
    /// sombre, texte blanc (ou sombre sur une couleur claire). `None` si
    /// aucune police ne convient.
    fn label(
        conn: &RustConnection,
        screen: &Screen,
        scale: f64,
        name: &str,
        (dark, fill, text): (u32, u32, u32),
    ) -> Result<Option<Label>, Error> {
        let font = conn.generate_id()?;
        let mut opened = false;
        for candidate in fonts(scale) {
            if conn.open_font(font, candidate.as_bytes())?.check().is_ok() {
                opened = true;
                break;
            }
        }
        if !opened {
            tracing::info!("nom du contrôleur non affiché : aucune police X");
            return Ok(None);
        }
        // UTF-16 ; hors du plan de base : « ? ».
        let chars: Vec<Char2b> = name
            .chars()
            .map(|c| u16::try_from(u32::from(c)).unwrap_or(u16::from(b'?')))
            .map(|u| Char2b {
                byte1: (u >> 8) as u8,
                byte2: u as u8,
            })
            .collect();
        let extents = conn.query_text_extents(font, &chars)?.reply()?;
        let (ascent, descent) = (i32::from(extents.font_ascent), i32::from(extents.font_descent));
        let pad_x = (6.0 * scale).round() as i32;
        let pad_y = (2.0 * scale).round() as i32;
        let width = extents.overall_width + 2 * pad_x;
        let height = ascent + descent + 2 * pad_y;
        let radius = f64::from(height) / 2.0;

        let pixmap = conn.generate_id()?;
        conn.create_pixmap(screen.root_depth, pixmap, screen.root, width as u16, height as u16)?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, pixmap, &CreateGCAux::new().foreground(dark).font(font))?;
        let all = Rectangle {
            x: 0,
            y: 0,
            width: width as u16,
            height: height as u16,
        };
        conn.poly_fill_rectangle(pixmap, gc, &[all])?;
        conn.change_gc(gc, &ChangeGCAux::new().foreground(fill))?;
        let inner = rows_to_rects(&rounded_rows(width - 2, height - 2, radius - 1.0), (1, 1));
        conn.poly_fill_rectangle(pixmap, gc, &inner)?;
        conn.change_gc(gc, &ChangeGCAux::new().foreground(text).background(fill))?;
        conn.image_text16(pixmap, gc, pad_x as i16, (pad_y + ascent) as i16, &chars)?;
        conn.free_gc(gc)?;
        conn.close_font(font)?;

        let shape = rows_to_rects(&rounded_rows(width, height, radius), (0, 0));
        let window = overlay_window(conn, screen, (width as u16, height as u16), pixmap, dark, &shape)?;
        Ok(Some(Label {
            window,
            pixmap,
            width,
            height,
        }))
    }

    pub struct Marker {
        conn: RustConnection,
        root: Window,
        window: Window,
        normal: Pixmap,
        flash: Pixmap,
        /// Décalage de la pointe dans la fenêtre.
        tip: i32,
        label: Option<Label>,
        /// Étiquette par rapport à la pointe, en pixels.
        label_at: (i32, i32),
        screen_size: (i32, i32),
        shown: bool,
        flashing: bool,
        /// Masquer le curseur système quand la flèche est affichée.
        hides_cursor: bool,
        /// Le curseur système est masqué par cette flèche.
        cursor_hidden: bool,
    }

    impl Marker {
        pub fn new(color: (u8, u8, u8), name: &str) -> Option<Self> {
            match Self::create(color, name) {
                Ok(m) => Some(m),
                Err(e) => {
                    tracing::info!("curseur du contrôleur non affiché : {e}");
                    None
                }
            }
        }

        fn create(color: (u8, u8, u8), name: &str) -> Result<Self, Error> {
            // Sous Wayland, une fenêtre X11 (XWayland) ne serait pas au
            // premier plan et ne masquerait pas le curseur.
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                return Err("session Wayland".into());
            }
            let (conn, screen_num) = x11rb::connect(None)?;
            conn.xfixes_query_version(4, 0)?.reply()?;
            conn.shape_query_version()?.reply()?;
            let screen = conn
                .setup()
                .roots
                .get(screen_num)
                .ok_or("écran X11 introuvable")?
                .clone();
            // Écrans très denses : flèche agrandie.
            let scale = (f64::from(screen.height_in_pixels) / 1200.0).round().max(1.0);
            let side = (SIDE * scale).ceil() as u16;
            let pixel = |(r, g, b): (u8, u8, u8)| -> Result<u32, Error> {
                let c = conn
                    .alloc_color(
                        screen.default_colormap,
                        u16::from(r) * 257,
                        u16::from(g) * 257,
                        u16::from(b) * 257,
                    )?
                    .reply()?;
                Ok(c.pixel)
            };
            let (dark, fill, white) = (pixel(DARK)?, pixel(color)?, pixel(FLASH)?);
            let text = pixel(text_color(color))?;

            // Deux images de fond (normale, claire) : le serveur X repeint
            // la fenêtre de lui-même, sans boucle d'événements.
            let points: Vec<Point> = ARROW
                .iter()
                .map(|&(x, y)| Point {
                    x: (x * scale).round() as i16,
                    y: (y * scale).round() as i16,
                })
                .collect();
            let gc = conn.generate_id()?;
            let mut pixmaps = [0; 2];
            for (i, fill) in [fill, white].into_iter().enumerate() {
                let pix = conn.generate_id()?;
                conn.create_pixmap(screen.root_depth, pix, screen.root, side, side)?;
                if i == 0 {
                    conn.create_gc(gc, pix, &CreateGCAux::new().foreground(dark))?;
                } else {
                    conn.change_gc(gc, &x11rb::protocol::xproto::ChangeGCAux::new().foreground(dark))?;
                }
                conn.poly_fill_rectangle(
                    pix,
                    gc,
                    &[Rectangle {
                        x: 0,
                        y: 0,
                        width: side,
                        height: side,
                    }],
                )?;
                conn.change_gc(gc, &x11rb::protocol::xproto::ChangeGCAux::new().foreground(fill))?;
                conn.fill_poly(pix, gc, PolyShape::NONCONVEX, CoordMode::ORIGIN, &points)?;
                pixmaps[i] = pix;
            }
            conn.free_gc(gc)?;

            // Forme : la flèche et son liseré, ligne par ligne.
            let mut rects = Vec::new();
            for row in 0..side as i16 {
                let mut start = None;
                for col in 0..=side as i16 {
                    let p = ((f64::from(col) + 0.5) / scale, (f64::from(row) + 0.5) / scale);
                    let inside = col < side as i16 && covers(p);
                    match (inside, start) {
                        (true, None) => start = Some(col),
                        (false, Some(a)) => {
                            rects.push(Rectangle {
                                x: a,
                                y: row,
                                width: (col - a) as u16,
                                height: 1,
                            });
                            start = None;
                        }
                        _ => {}
                    }
                }
            }
            let window = overlay_window(&conn, &screen, (side, side), pixmaps[0], dark, &rects)?;
            let label = if name.is_empty() {
                None
            } else {
                label(&conn, &screen, scale, name, (dark, fill, text))?
            };
            conn.flush()?;
            Ok(Self {
                conn,
                root: screen.root,
                window,
                normal: pixmaps[0],
                flash: pixmaps[1],
                tip: (ARROW[0].0 * scale).round() as i32,
                label,
                label_at: ((LABEL_AT.0 * scale).round() as i32, (LABEL_AT.1 * scale).round() as i32),
                screen_size: (i32::from(screen.width_in_pixels), i32::from(screen.height_in_pixels)),
                shown: false,
                flashing: false,
                hides_cursor: false,
                cursor_hidden: false,
            })
        }

        /// Masque ou rend le curseur système selon l'état de la flèche.
        fn sync_cursor(&mut self) {
            let hide = self.shown && self.hides_cursor;
            if hide != self.cursor_hidden {
                let _ = if hide {
                    self.conn.xfixes_hide_cursor(self.root).map(drop)
                } else {
                    self.conn.xfixes_show_cursor(self.root).map(drop)
                };
                self.cursor_hidden = hide;
            }
        }

        pub fn set_hides_cursor(&mut self, hides: bool) {
            self.hides_cursor = hides;
            self.sync_cursor();
            let _ = self.conn.flush();
        }

        pub fn show_at(&mut self, x: i32, y: i32) {
            let aux = ConfigureWindowAux::new()
                .x(x - self.tip)
                .y(y - self.tip)
                .stack_mode(StackMode::ABOVE);
            if let Some(label) = &self.label {
                let (lx, ly) = label_place((x, y), self.label_at, (label.width, label.height), self.screen_size);
                let aux = ConfigureWindowAux::new().x(lx).y(ly).stack_mode(StackMode::ABOVE);
                let _ = self.conn.configure_window(label.window, &aux);
            }
            let _ = self.conn.configure_window(self.window, &aux);
            if !self.shown {
                if let Some(label) = &self.label {
                    let _ = self.conn.map_window(label.window);
                }
                let _ = self.conn.map_window(self.window);
                self.shown = true;
            }
            self.sync_cursor();
            let _ = self.conn.flush();
        }

        pub fn hide(&mut self) {
            if self.shown {
                let _ = self.conn.unmap_window(self.window);
                if let Some(label) = &self.label {
                    let _ = self.conn.unmap_window(label.window);
                }
                self.shown = false;
                self.sync_cursor();
                let _ = self.conn.flush();
            }
        }

        pub fn set_flash(&mut self, flash: bool) {
            if flash == self.flashing {
                return;
            }
            self.flashing = flash;
            let pix = if flash { self.flash } else { self.normal };
            let _ = self
                .conn
                .change_window_attributes(self.window, &ChangeWindowAttributesAux::new().background_pixmap(pix));
            let _ = self.conn.clear_area(false, self.window, 0, 0, 0, 0);
            let _ = self.conn.flush();
        }

        pub fn tick(&mut self) {}

        pub fn pointer(&self) -> Option<(i32, i32)> {
            let r = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
            Some((r.root_x.into(), r.root_y.into()))
        }
    }

    impl Drop for Marker {
        fn drop(&mut self) {
            self.hide();
            let _ = self.conn.destroy_window(self.window);
            let _ = self.conn.free_pixmap(self.normal);
            let _ = self.conn.free_pixmap(self.flash);
            if let Some(label) = &self.label {
                let _ = self.conn.destroy_window(label.window);
                let _ = self.conn.free_pixmap(label.pixmap);
            }
            let _ = self.conn.flush();
        }
    }
}

#[cfg(windows)]
#[path = "marker_windows.rs"]
mod imp;

#[cfg(target_os = "macos")]
#[path = "marker_macos.rs"]
mod imp;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod imp {
    pub struct Marker;

    impl Marker {
        pub fn new(_: (u8, u8, u8), _: &str) -> Option<Self> {
            None
        }
        pub fn show_at(&mut self, _: i32, _: i32) {}
        pub fn set_hides_cursor(&mut self, _: bool) {}
        pub fn hide(&mut self) {}
        pub fn set_flash(&mut self, _: bool) {}
        pub fn tick(&mut self) {}
        pub fn pointer(&self) -> Option<(i32, i32)> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{covers, label_place, label_text, rounded_rows};

    #[test]
    fn arrow_shape() {
        assert!(covers((2.5, 2.5)), "pointe");
        assert!(covers((5.0, 12.0)), "corps");
        assert!(covers((12.0, 23.0)), "queue");
        assert!(!covers((15.0, 5.0)), "à droite de la pointe");
        assert!(!covers((29.0, 29.0)));
    }

    #[test]
    fn label_near_edges() {
        let place = |x, y| label_place((x, y), (14, 20), (60, 16), (1920, 1080));
        assert_eq!(place(100, 100), (114, 120));
        assert_eq!(place(1900, 100), (1836, 120), "à gauche de la pointe");
        assert_eq!(place(100, 1070), (114, 1048), "au-dessus de la pointe");
    }

    #[test]
    fn label() {
        assert_eq!(label_text("  Poste\u{7} B "), "Poste B");
        let long = "x".repeat(40);
        assert_eq!(label_text(&long).chars().count(), 32);
        assert!(label_text(&long).ends_with('…'));
        // Pastille de 20 × 10 : coins arrondis, milieu plein.
        let rows = rounded_rows(20, 10, 5.0);
        assert_eq!(rows.len(), 10);
        assert!(rows[0].0 > 0 && rows[0].2 < 20);
        assert_eq!(rows[5], (0, 5, 20));
    }
}
