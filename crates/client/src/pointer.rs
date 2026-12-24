//! Curseurs des contrôleurs sur l'écran de l'hôte, sous Windows : une flèche
//! à la couleur de chacun, avec son nom dessous, dans une petite fenêtre
//! transparente au premier
//! plan que les clics traversent ; elle s'éclaire à chaque clic. Le curseur
//! système ne peut pas être masqué sans risque : la flèche, plus grande,
//! l'entoure.
//!
//! Sous Linux (X11), les flèches sont dessinées par la session hôte elle-même
//! (`synkeus_system::marker`) ; rien sous macOS pour l'instant.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// Côté de la fenêtre, en pixels logiques ; la flèche est dessinée dans son
/// coin, la pointe en (2, 2) (voir `pointeur.html`).
const SIZE: f64 = 200.0;
const TIP: f64 = 2.0;
/// Un curseur disparaît après ce délai sans mouvement de son contrôleur.
const IDLE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct PointerOverlay(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    /// Par contrôleur (numéro).
    arrows: HashMap<String, Arrow>,
    /// Écran partagé (celui que capture l'hôte) : position et taille.
    monitor: Option<(i32, i32, u32, u32)>,
    watchdog: bool,
    /// Pour des noms de fenêtres uniques.
    created: u64,
}

struct Arrow {
    window: WebviewWindow,
    /// Position de la pointe dans la fenêtre, en pixels physiques.
    tip: i32,
    last_move: Instant,
    shown: bool,
}

impl PointerOverlay {
    /// Le contrôleur `peer` (nommé `name`, de couleur `color`, `#rrggbb`) a
    /// bougé (ou cliqué) en `x`, `y`, normalisés.
    #[allow(clippy::too_many_arguments)]
    pub fn moved(&self, app: &AppHandle, peer: &str, name: &str, color: &str, x: f32, y: f32, click: bool) {
        if !cfg!(windows) {
            return;
        }
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !s.arrows.contains_key(peer) {
            s.created += 1;
            match create(app, s.created, color, name) {
                Ok(window) => {
                    let scale = window.scale_factor().unwrap_or(1.0);
                    let arrow = Arrow {
                        window,
                        tip: (TIP * scale).round() as i32,
                        last_move: Instant::now(),
                        shown: false,
                    };
                    s.arrows.insert(peer.to_string(), arrow);
                }
                Err(e) => {
                    tracing::warn!("curseur du contrôleur impossible : {e}");
                    return;
                }
            }
        }
        if s.monitor.is_none() {
            s.monitor = app.primary_monitor().ok().flatten().map(|m| {
                let (p, size) = (m.position(), m.size());
                (p.x, p.y, size.width, size.height)
            });
        }
        let Some((mx, my, mw, mh)) = s.monitor else {
            return;
        };
        let tx = mx + (x.clamp(0.0, 1.0) * mw as f32) as i32;
        let ty = my + (y.clamp(0.0, 1.0) * mh as f32) as i32;
        let arrow = s.arrows.get_mut(peer).expect("créée plus haut");
        let _ = arrow
            .window
            .set_position(PhysicalPosition::new(tx - arrow.tip, ty - arrow.tip));
        if !arrow.shown {
            let _ = arrow.window.show();
            let _ = arrow.window.set_ignore_cursor_events(true);
        }
        if click {
            let _ = arrow.window.eval("pulse()");
        }
        arrow.shown = true;
        arrow.last_move = Instant::now();
        if !s.watchdog {
            s.watchdog = true;
            let app = app.clone();
            std::thread::Builder::new()
                .name("synkeus-pointeur".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(Duration::from_millis(200));
                        if let Some(overlay) = app.try_state::<PointerOverlay>() {
                            overlay.hide_if_idle();
                        }
                    }
                })
                .ok();
        }
    }

    /// Ne garde que les curseurs des contrôleurs `present`.
    pub fn keep(&self, present: &[&str]) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.arrows.retain(|peer, arrow| {
            let keep = present.contains(&peer.as_str());
            if !keep {
                // `destroy` et non `close` : pas d'événement de fermeture.
                let _ = arrow.window.destroy();
            }
            keep
        });
    }

    /// Fin de session : les curseurs disparaissent, l'écran sera relu à la suivante.
    pub fn end(&self) {
        self.keep(&[]);
        self.0.lock().unwrap_or_else(|e| e.into_inner()).monitor = None;
    }

    fn hide_if_idle(&self) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        for arrow in s.arrows.values_mut() {
            if arrow.shown && arrow.last_move.elapsed() > IDLE {
                let _ = arrow.window.hide();
                arrow.shown = false;
            }
        }
    }
}

fn create(app: &AppHandle, n: u64, color: &str, name: &str) -> tauri::Result<WebviewWindow> {
    // Seulement `#rrggbb` : la couleur passe dans l'adresse de la page.
    let color: String = color
        .trim_start_matches('#')
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(6)
        .collect();
    // Le nom, encodé pour l'adresse (lettres, chiffres et `-._~` tels quels).
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(32)
        .collect::<String>()
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    let url = format!("pointeur.html#grand,{color},{name}");
    WebviewWindowBuilder::new(app, format!("pointeur-{n}"), WebviewUrl::App(url.into()))
        .title("SynKeus — curseur du contrôleur")
        .inner_size(SIZE, SIZE)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .visible(false)
        .build()
}
