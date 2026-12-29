//! Côté hôte d'une session : capture de l'écran (envoyée en H.264, ou en
//! JPEG si un contrôleur ne sait pas décoder le H.264) et injection des
//! événements souris et clavier reçus des contrôleurs. Chaque contrôleur
//! occupe une place (`slot`) qui fixe la couleur de son curseur.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use image::ExtendedColorType;
use image::codecs::jpeg::JpegEncoder;
use openh264::OpenH264API;
use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate, FrameType, Profile, RateControlMode, UsageType};
use openh264::formats::{RgbaSliceU8, YUVBuffer};
use synkeus_proto::{BIN_FRAME_H264, BIN_FRAME_JPEG, H264_KEYFRAME, MouseButton, PeerMsg};
use tokio::sync::mpsc;

use crate::config::VideoSettings;
use crate::inject::{Button, Held, Injector, SYSTEM_REPEATS};

/// Zone de l'écran partagé dans le repère des coordonnées de la souris.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Geometry {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

/// Session hôte en cours. La capture et l'injection tournent dans deux fils
/// d'exécution dédiés, arrêtés quand la session est abandonnée (`Drop`).
pub struct HostSession {
    stop: Arc<AtomicBool>,
    video: Arc<VideoControl>,
    input_tx: Option<std::sync::mpsc::Sender<Input>>,
}

/// Pour le fil d'injection.
enum Input {
    /// Événement du contrôleur `slot`.
    Event(usize, PeerMsg),
    /// Le contrôleur `slot` est parti : relâcher ce qu'il tenait enfoncé.
    Leave(usize),
    /// Nom du contrôleur `slot`, affiché sous sa flèche (`None` : pas de
    /// flèche pour lui).
    Arrow(usize, Option<String>),
}

/// Réglages vidéo modifiés pendant la session selon les contrôleurs.
#[derive(Default)]
struct VideoControl {
    /// Tous les contrôleurs savent décoder le H.264.
    h264: AtomicBool,
    /// Un contrôleur demande une image clé (ou une image complète, en JPEG).
    keyframe: AtomicBool,
    /// Un contrôleur affiche le curseur de l'hôte.
    cursor: AtomicBool,
}

impl HostSession {
    pub fn start(frames: mpsc::Sender<Bytes>, output: mpsc::UnboundedSender<PeerMsg>, video: VideoSettings) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let control = Arc::new(VideoControl::default());
        let geometry = Arc::new(Mutex::new(None));
        let (input_tx, input_rx) = std::sync::mpsc::channel();

        {
            let stop = stop.clone();
            let control = control.clone();
            let geometry = geometry.clone();
            let output = output.clone();
            std::thread::Builder::new()
                .name("synkeus-capture".into())
                .spawn(move || capture_loop(stop, control, geometry, frames, output, video))
                .expect("création du fil de capture");
        }
        {
            let stop = stop.clone();
            let control = control.clone();
            let geometry = geometry.clone();
            let output = output.clone();
            std::thread::Builder::new()
                .name("synkeus-cursor".into())
                .spawn(move || cursor_loop(stop, control, geometry, output))
                .expect("création du fil du curseur");
        }
        let (marker_tx, marker_rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("synkeus-marker".into())
            .spawn(move || marker_loop(marker_rx))
            .expect("création du fil du curseur du contrôleur");
        std::thread::Builder::new()
            .name("synkeus-input".into())
            .spawn(move || input_loop(input_rx, geometry, output, marker_tx))
            .expect("création du fil d'injection");

        Self {
            stop,
            video: control,
            input_tx: Some(input_tx),
        }
    }

    /// Tous les contrôleurs savent (ou non) décoder le H.264.
    pub fn set_h264(&self, enabled: bool) {
        self.video.h264.store(enabled, Ordering::Relaxed);
    }

    /// Un contrôleur au moins affiche (ou non) le curseur de l'hôte.
    pub fn set_cursor(&self, enabled: bool) {
        self.video.cursor.store(enabled, Ordering::Relaxed);
    }

    /// Un contrôleur a perdu une image, ou vient d'arriver : la prochaine
    /// sera une image clé (en JPEG : une image, même inchangée).
    pub fn request_keyframe(&self) {
        self.video.keyframe.store(true, Ordering::Relaxed);
    }

    /// Transmet un événement du contrôleur `slot` (souris, clavier).
    pub fn input(&self, slot: usize, msg: PeerMsg) {
        if let Some(tx) = &self.input_tx {
            let _ = tx.send(Input::Event(slot, msg));
        }
    }

    /// Nom du contrôleur `slot`, à afficher sous sa flèche, ou `None` pour ne
    /// pas montrer de flèche : avant ses premiers mouvements.
    pub fn arrow(&self, slot: usize, name: Option<String>) {
        if let Some(tx) = &self.input_tx {
            let _ = tx.send(Input::Arrow(slot, name));
        }
    }

    /// Le contrôleur `slot` est parti.
    pub fn leave(&self, slot: usize) {
        if let Some(tx) = &self.input_tx {
            let _ = tx.send(Input::Leave(slot));
        }
    }
}

impl Drop for HostSession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Fermer le canal termine le fil d'injection, qui relâche les touches.
        self.input_tx.take();
        #[cfg(target_os = "android")]
        synkeus_system::android::session_over();
    }
}

fn host_error(output: &mpsc::UnboundedSender<PeerMsg>, message: String) {
    tracing::warn!("{message}");
    let _ = output.send(PeerMsg::HostError { message });
}

/// Les écrans de l'hôte, capturés ensemble : le contrôleur voit tout le
/// bureau (rectangle qui englobe tous les écrans, vide en noir), et les
/// coordonnées de la souris et du curseur se rapportent à ce rectangle.
#[cfg(not(target_os = "android"))]
struct Screens {
    monitors: Vec<(xcap::Monitor, Geometry)>,
    /// Rectangle englobant, en coordonnées du bureau (celles de la souris).
    bounds: Geometry,
}

/// Android : le seul écran du téléphone, que l'application capture.
#[cfg(target_os = "android")]
struct Screens {
    bounds: Geometry,
}

#[cfg(target_os = "android")]
impl Screens {
    fn detect() -> Result<Self, String> {
        let (width, height) = synkeus_system::android::screen().ok_or("l'écran du téléphone n'est pas partagé")?;
        Ok(Self {
            bounds: Geometry {
                x: 0,
                y: 0,
                width,
                height,
            },
        })
    }

    fn count(&self) -> usize {
        1
    }

    fn capture(&self) -> Result<image::RgbaImage, String> {
        synkeus_system::android::frame()
            .and_then(|f| image::RgbaImage::from_raw(f.width, f.height, f.pixels))
            .ok_or_else(|| "l'écran du téléphone n'est plus partagé".into())
    }
}

#[cfg(not(target_os = "android"))]
impl Screens {
    fn count(&self) -> usize {
        self.monitors.len()
    }

    fn detect() -> Result<Self, String> {
        let all = xcap::Monitor::all().map_err(|e| format!("écrans introuvables : {e}"))?;
        let mut monitors: Vec<_> = all
            .into_iter()
            .filter_map(|m| {
                let s = physical_scale(&m);
                let g = Geometry {
                    x: (f64::from(m.x().ok()?) * s).round() as i32,
                    y: (f64::from(m.y().ok()?) * s).round() as i32,
                    width: (f64::from(m.width().ok()?) * s).round() as u32,
                    height: (f64::from(m.height().ok()?) * s).round() as u32,
                };
                (g.width > 0 && g.height > 0).then_some((m, g))
            })
            .collect();
        if monitors.is_empty() {
            return Err("aucun écran détecté".into());
        }
        // De gauche à droite, puis de haut en bas : un ordre stable.
        monitors.sort_by_key(|(_, g)| (g.x, g.y));
        let bounds = bounding(monitors.iter().map(|(_, g)| *g));
        Ok(Self { monitors, bounds })
    }

    /// Une image de tout le bureau. Avec un seul écran, sa capture telle
    /// quelle ; avec plusieurs, les captures assemblées à l'échelle du premier
    /// (pixels réels d'un écran haute densité gardés quand tous ont la même).
    fn capture(&self) -> Result<image::RgbaImage, String> {
        if let [(monitor, _)] = self.monitors.as_slice() {
            return monitor.capture_image().map_err(|e| e.to_string());
        }
        let mut images = Vec::with_capacity(self.monitors.len());
        for (monitor, geo) in &self.monitors {
            images.push((monitor.capture_image().map_err(|e| e.to_string())?, *geo));
        }
        Ok(assemble(&images, self.bounds))
    }
}

/// Facteur qui ramène la place et la taille d'un écran données par xcap en
/// pixels réels. Sous X11, xcap les divise par l'échelle de l'affichage
/// (Xft.dpi / 96 : 2 avec une mise à l'échelle à 200 %), alors que la souris
/// (XTest), le curseur et les flèches des contrôleurs sont en pixels réels :
/// sans ce facteur, le pointeur allait à mi-chemin de l'endroit visé.
/// Ailleurs, xcap donne déjà les unités de la souris (pixels sous Windows,
/// points sous macOS).
#[cfg(not(target_os = "android"))]
fn physical_scale(monitor: &xcap::Monitor) -> f64 {
    if !cfg!(target_os = "linux") || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return 1.0;
    }
    monitor
        .scale_factor()
        .map(f64::from)
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(1.0)
}

/// Rectangle qui englobe des rectangles.
#[cfg_attr(target_os = "android", allow(dead_code))]
fn bounding(rects: impl Iterator<Item = Geometry>) -> Geometry {
    let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for g in rects {
        x0 = x0.min(i64::from(g.x));
        y0 = y0.min(i64::from(g.y));
        x1 = x1.max(i64::from(g.x) + i64::from(g.width));
        y1 = y1.max(i64::from(g.y) + i64::from(g.height));
    }
    if x0 > x1 {
        return Geometry {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    Geometry {
        x: x0 as i32,
        y: y0 as i32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    }
}

/// Assemble les captures des écrans dans une image du rectangle englobant.
/// L'échelle (pixels de l'image par unité du bureau) est celle du premier
/// écran ; une capture d'une autre échelle est redimensionnée.
#[cfg_attr(target_os = "android", allow(dead_code))]
fn assemble(images: &[(image::RgbaImage, Geometry)], bounds: Geometry) -> image::RgbaImage {
    let scale = images
        .first()
        .map(|(img, g)| f64::from(img.width()) / f64::from(g.width.max(1)))
        .unwrap_or(1.0);
    let px = |v: f64| (v * scale).round().max(0.0) as u32;
    let (w, h) = (px(f64::from(bounds.width)).max(1), px(f64::from(bounds.height)).max(1));
    let mut out = image::RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255]));
    for (img, g) in images {
        let (tw, th) = (px(f64::from(g.width)).max(1), px(f64::from(g.height)).max(1));
        let resized;
        let tile = if img.dimensions() == (tw, th) {
            img
        } else {
            resized = image::imageops::resize(img, tw, th, image::imageops::FilterType::Triangle);
            &resized
        };
        let x = px(f64::from(g.x - bounds.x));
        let y = px(f64::from(g.y - bounds.y));
        image::imageops::replace(&mut out, tile, i64::from(x), i64::from(y));
    }
    out
}

/// Envoie la position et la forme du curseur quand elles changent (la
/// capture d'écran ne contient pas le curseur).
fn cursor_loop(
    stop: Arc<AtomicBool>,
    control: Arc<VideoControl>,
    geometry: Arc<Mutex<Option<Geometry>>>,
    output: mpsc::UnboundedSender<PeerMsg>,
) {
    use base64::Engine;
    let Some(mut watcher) = synkeus_system::cursor::Watcher::new() else {
        tracing::info!("curseur de l'hôte non transmis : non pris en charge sur ce système");
        return;
    };
    let mut sent_shapes = std::collections::HashSet::new();
    let mut last = None;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(30));
        if !control.cursor.load(Ordering::Relaxed) {
            continue;
        }
        let Some(geo) = *geometry.lock().unwrap_or_else(|e| e.into_inner()) else {
            continue;
        };
        let Some(state) = watcher.poll() else {
            continue;
        };
        if geo.width == 0 || geo.height == 0 {
            continue;
        }
        let x = (state.x - geo.x) as f32 / geo.width as f32;
        let y = (state.y - geo.y) as f32 / geo.height as f32;
        let visible = state.visible && (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y);
        let mut shape = 0;
        if let Some(s) = &state.shape {
            shape = s.id;
            if sent_shapes.insert(s.id) {
                let _ = output.send(PeerMsg::CursorShape {
                    id: s.id,
                    width: s.width,
                    height: s.height,
                    hot_x: s.hot_x,
                    hot_y: s.hot_y,
                    rgba: base64::engine::general_purpose::STANDARD.encode(&s.rgba),
                });
            }
        }
        let current = (x, y, visible, shape);
        if last != Some(current) {
            last = Some(current);
            let _ = output.send(PeerMsg::Cursor { x, y, visible, shape });
        }
    }
}

/// La capture est signalée en panne après ce nombre d'échecs de suite.
const CAPTURE_ERRORS: u32 = 10;

fn capture_failure(error: &str) -> String {
    if cfg!(windows) {
        format!(
            "écran momentanément invisible ({error}). Windows affiche peut-être une demande d'autorisation ou l'écran de verrouillage, que seul le service système de SynKeus peut montrer."
        )
    } else {
        format!("la capture d'écran échoue : {error}")
    }
}

/// Intervalle entre deux vérifications des écrans branchés.
const SCREENS_RECHECK: Duration = if cfg!(target_os = "android") {
    // Le téléphone tourne : les gestes doivent suivre tout de suite.
    Duration::from_millis(200)
} else {
    Duration::from_secs(3)
};

fn capture_loop(
    stop: Arc<AtomicBool>,
    control: Arc<VideoControl>,
    geometry: Arc<Mutex<Option<Geometry>>>,
    frames: mpsc::Sender<Bytes>,
    output: mpsc::UnboundedSender<PeerMsg>,
    video: VideoSettings,
) {
    if let Some(p) = synkeus_system::permissions(false)
        && !p.screen
    {
        let message = if cfg!(target_os = "android") {
            "en attente du partage de l'écran : le téléphone demande à la personne de l'accepter."
        } else {
            // Sans elle, macOS donne une image du seul fond d'écran, sans erreur.
            "autorisez SynKeus dans Réglages Système → Confidentialité et sécurité → Enregistrement de l'écran, puis relancez-le : seul le fond d'écran est visible."
        };
        host_error(&output, message.into());
        synkeus_system::permissions(true);
    }
    synkeus_system::follow_input_desktop();
    // Aucun écran (en veille, débranché…) : on attend qu'il revienne.
    let mut signalled = false;
    let mut screens = loop {
        match Screens::detect() {
            Ok(s) => break s,
            // Android : déjà dit plus haut, la personne doit d'abord répondre.
            Err(_) if cfg!(target_os = "android") => {}
            Err(e) if !signalled => {
                signalled = true;
                host_error(&output, format!("capture d'écran impossible : {e}"));
            }
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_millis(500));
        if stop.load(Ordering::Relaxed) {
            return;
        }
        synkeus_system::follow_input_desktop();
    };
    *geometry.lock().unwrap_or_else(|e| e.into_inner()) = Some(screens.bounds);
    let mut detected = Instant::now();

    let fps = video.fps.clamp(1, 60);
    let interval = Duration::from_secs_f64(1.0 / f64::from(fps));
    let quality = video.quality.clamp(10, 100);
    let mut h264: Option<H264> = None;
    let mut h264_broken = !video.h264;
    let mut last_raw: Vec<u8> = Vec::new();
    let mut last_size = (0, 0);
    let mut last_sent = Instant::now();
    let mut errors = 0;

    while !stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        // Windows : suivre l'écran de connexion et les invites UAC.
        synkeus_system::follow_input_desktop();
        let sleep = || {
            if let Some(rest) = interval.checked_sub(started.elapsed()) {
                std::thread::sleep(rest);
            }
        };
        // File pleine : le réseau ne suit pas. On ne capture pas, pour ne
        // jamais perdre une image H.264 (les suivantes en dépendent).
        if frames.capacity() == 0 {
            sleep();
            continue;
        }
        let use_h264 = control.h264.load(Ordering::Relaxed) && !h264_broken;
        // Un écran branché, débranché ou déplacé : on suit.
        if detected.elapsed() >= SCREENS_RECHECK {
            detected = Instant::now();
            if let Ok(now) = Screens::detect()
                && (now.bounds != screens.bounds || now.count() != screens.count())
            {
                tracing::info!("écrans de l'hôte changés : {} écran(s)", now.count());
                *geometry.lock().unwrap_or_else(|e| e.into_inner()) = Some(now.bounds);
                screens = now;
            }
        }
        let img = match screens.capture() {
            Ok(img) => {
                if errors >= CAPTURE_ERRORS {
                    tracing::info!("capture d'écran rétablie");
                    control.keyframe.store(true, Ordering::Relaxed);
                }
                errors = 0;
                img
            }
            // Souvent passager : invite UAC ou écran verrouillé de Windows
            // (invisibles sans le service système), changement d'écran… On
            // le signale une fois, et on continue d'essayer.
            Err(e) => {
                errors += 1;
                if errors == CAPTURE_ERRORS {
                    host_error(&output, capture_failure(&e));
                }
                if errors >= CAPTURE_ERRORS {
                    std::thread::sleep(Duration::from_millis(300));
                }
                sleep();
                continue;
            }
        };
        // Image inchangée : rien à envoyer, sauf une image de rappel toutes
        // les 2 s (qui révèle au contrôleur une éventuelle image perdue) ou
        // une image clé demandée.
        let unchanged = img.as_raw() == &last_raw;
        let keyframe = control.keyframe.swap(false, Ordering::Relaxed);
        if unchanged && !keyframe && last_sent.elapsed() < Duration::from_secs(2) {
            sleep();
            continue;
        }
        let scaled = scale(&img, video.max_width, use_h264);
        let size = scaled.dimensions();
        if size != last_size {
            last_size = size;
            let _ = output.send(PeerMsg::ScreenInfo {
                width: size.0,
                height: size.1,
                os: std::env::consts::OS.into(),
            });
        }

        let frame = if use_h264 {
            if h264.as_ref().is_none_or(|e| e.size != size) {
                match H264::new(size, fps, video.bitrate_kbps) {
                    Ok(e) => h264 = Some(e),
                    Err(e) => {
                        tracing::warn!("encodeur H.264 indisponible, passage au JPEG : {e}");
                        h264_broken = true;
                        h264 = None;
                    }
                }
            }
            match &mut h264 {
                Some(enc) => {
                    if keyframe {
                        enc.force_keyframe();
                    }
                    match enc.encode(&scaled) {
                        Ok(frame) => frame,
                        Err(e) => {
                            tracing::warn!("encodage H.264 : {e}");
                            h264 = None;
                            None
                        }
                    }
                }
                None => Some(jpeg(&scaled, quality)),
            }
        } else {
            h264 = None;
            Some(jpeg(&scaled, quality))
        };
        // La place a été vérifiée plus haut : seul ce fil remplit la file.
        if let Some(frame) = frame
            && frames.try_send(frame).is_ok()
        {
            last_sent = Instant::now();
        }
        last_raw = img.into_raw();
        sleep();
    }
}

/// Réduit l'image si elle dépasse `max_width`. Le H.264 exige des
/// dimensions paires.
fn scale(img: &image::RgbaImage, max_width: u32, even: bool) -> Cow<'_, image::RgbaImage> {
    let (mut w, mut h) = img.dimensions();
    if max_width > 0 && w > max_width {
        h = (u64::from(h) * u64::from(max_width) / u64::from(w)).max(1) as u32;
        w = max_width;
    }
    if even {
        w = (w & !1).max(2);
        h = (h & !1).max(2);
    }
    if (w, h) == img.dimensions() {
        Cow::Borrowed(img)
    } else if w <= img.width() && h <= img.height() && img.width() - w <= 1 && img.height() - h <= 1 {
        // Simple ligne ou colonne en trop : on la retire.
        Cow::Owned(image::imageops::crop_imm(img, 0, 0, w, h).to_image())
    } else {
        Cow::Owned(image::imageops::resize(
            img,
            w,
            h,
            image::imageops::FilterType::Triangle,
        ))
    }
}

/// Encode l'image en JPEG : `[1][JPEG]`.
fn jpeg(img: &image::RgbaImage, quality: u8) -> Bytes {
    let (w, h) = img.dimensions();
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for px in img.as_raw().as_chunks::<4>().0 {
        rgb.extend_from_slice(&px[..3]);
    }
    let mut out = Vec::with_capacity(rgb.len() / 10 + 1);
    out.push(BIN_FRAME_JPEG);
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode(&rgb, w, h, ExtendedColorType::Rgb8)
        .expect("l'encodage JPEG en mémoire n'échoue pas");
    Bytes::from(out)
}

/// Encodeur H.264 (OpenH264) pour une taille d'image donnée.
struct H264 {
    size: (u32, u32),
    encoder: Encoder,
    yuv: YUVBuffer,
    seq: u32,
}

impl H264 {
    fn new(size: (u32, u32), fps: u8, bitrate_kbps: u32) -> Result<Self, openh264::Error> {
        let (w, h) = size;
        let auto = (u64::from(w) * u64::from(h) * u64::from(fps) / 8).clamp(1_000_000, 8_000_000) as u32;
        let bps = if bitrate_kbps > 0 {
            bitrate_kbps.saturating_mul(1000)
        } else {
            auto
        };
        let config = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .profile(Profile::Baseline)
            .rate_control_mode(RateControlMode::Bitrate)
            .bitrate(BitRate::from_bps(bps))
            .max_frame_rate(FrameRate::from_hz(f32::from(fps)))
            // Une image identique produit une petite image P au lieu d'être
            // sautée : l'image de rappel garde son rôle.
            .skip_frames(false);
        Ok(Self {
            size,
            encoder: Encoder::with_api_config(OpenH264API::from_source(), config)?,
            yuv: YUVBuffer::new(w as usize, h as usize),
            seq: 0,
        })
    }

    fn force_keyframe(&mut self) {
        self.encoder.force_intra_frame();
    }

    /// Encode une image : `[5][drapeaux][numéro][Annex B]`, ou `None` si
    /// l'encodeur n'a rien produit.
    fn encode(&mut self, img: &image::RgbaImage) -> Result<Option<Bytes>, openh264::Error> {
        let (w, h) = self.size;
        self.yuv
            .read_rgba8(RgbaSliceU8::new(img.as_raw(), (w as usize, h as usize)));
        let bitstream = self.encoder.encode(&self.yuv)?;
        let key = match bitstream.frame_type() {
            FrameType::IDR | FrameType::I => true,
            FrameType::P | FrameType::IPMixed => false,
            FrameType::Skip | FrameType::Invalid => return Ok(None),
        };
        let mut out = Vec::with_capacity(6 + 64 * 1024);
        out.push(BIN_FRAME_H264);
        out.push(if key { H264_KEYFRAME } else { 0 });
        out.extend_from_slice(&self.seq.to_be_bytes());
        bitstream.write_vec(&mut out);
        self.seq = self.seq.wrapping_add(1);
        Ok(Some(Bytes::from(out)))
    }
}

/// Pour les curseurs des contrôleurs affichés sur l'écran de l'hôte.
enum MarkerEvent {
    /// Le contrôleur `slot` a placé le pointeur là (pixels de l'écran).
    Move(usize, i32, i32),
    Click(usize),
    Leave(usize),
    Name(usize, String),
}

/// Le curseur d'un contrôleur sur l'écran de l'hôte.
struct ShownMarker {
    marker: synkeus_system::marker::Marker,
    last: Option<(i32, i32)>,
    shown: bool,
    last_move: Instant,
    flash_until: Option<Instant>,
}

/// Affiche le curseur de chaque contrôleur sur l'écran de l'hôte, à sa
/// couleur, pour la personne assise devant : il suit son pointeur, s'éclaire
/// aux clics, et s'efface quand le contrôleur ne bouge plus. Le pointeur réel
/// est celui du dernier qui a bougé : seule sa flèche masque le curseur
/// système, et elle s'efface dès que la souris bouge sur place.
fn marker_loop(rx: std::sync::mpsc::Receiver<MarkerEvent>) {
    use std::sync::mpsc::RecvTimeoutError;
    /// Effacé après ce délai sans mouvement du contrôleur.
    const IDLE: Duration = Duration::from_secs(3);
    /// Juste après un mouvement, le pointeur n'est peut-être pas encore
    /// arrivé : pas de comparaison pendant ce délai.
    const SETTLE: Duration = Duration::from_millis(250);
    const FLASH: Duration = Duration::from_millis(250);
    /// Écart (pixels) au-delà duquel la souris a été bougée sur place.
    const TOLERANCE: i32 = 4;

    let mut markers: HashMap<usize, ShownMarker> = HashMap::new();
    let mut names: HashMap<usize, String> = HashMap::new();
    // Celui qui a bougé le pointeur en dernier.
    let mut owner: Option<usize> = None;
    // Faux dès qu'un curseur n'a pas pu être créé (pas de X11) : on n'essaie plus.
    let mut supported = true;
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(MarkerEvent::Move(slot, x, y)) => {
                if !supported {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(entry) = markers.entry(slot) {
                    let color = synkeus_proto::CONTROLLER_COLORS[slot % synkeus_proto::MAX_VIEWERS];
                    let name = names.get(&slot).map_or("", String::as_str);
                    let Some(marker) = synkeus_system::marker::Marker::new(color, name) else {
                        supported = false;
                        continue;
                    };
                    entry.insert(ShownMarker {
                        marker,
                        last: None,
                        shown: false,
                        last_move: Instant::now(),
                        flash_until: None,
                    });
                }
                if owner != Some(slot) {
                    if let Some(previous) = owner.and_then(|o| markers.get_mut(&o)) {
                        previous.marker.set_hides_cursor(false);
                    }
                    owner = Some(slot);
                }
                let m = markers.get_mut(&slot).expect("créé plus haut");
                m.marker.set_hides_cursor(true);
                m.marker.show_at(x, y);
                (m.last, m.shown, m.last_move) = (Some((x, y)), true, Instant::now());
            }
            Ok(MarkerEvent::Click(slot)) => {
                if let Some(m) = markers.get_mut(&slot)
                    && let Some((x, y)) = m.last
                {
                    m.marker.show_at(x, y);
                    m.marker.set_flash(true);
                    (m.shown, m.last_move) = (true, Instant::now());
                    m.flash_until = Some(Instant::now() + FLASH);
                }
            }
            Ok(MarkerEvent::Name(slot, name)) => {
                names.insert(slot, name);
            }
            Ok(MarkerEvent::Leave(slot)) => {
                // Détruit, la flèche disparaît et rend le curseur système.
                markers.remove(&slot);
                names.remove(&slot);
                if owner == Some(slot) {
                    owner = None;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        for (slot, m) in &mut markers {
            m.marker.tick();
            if m.flash_until.is_some_and(|t| Instant::now() >= t) {
                m.marker.set_flash(false);
                m.flash_until = None;
            }
            let (true, Some((tx, ty))) = (m.shown, m.last) else {
                continue;
            };
            let since = m.last_move.elapsed();
            let taken_back = owner == Some(*slot)
                && since > SETTLE
                && m.marker
                    .pointer()
                    .is_some_and(|(x, y)| (x - tx).abs() > TOLERANCE || (y - ty).abs() > TOLERANCE);
            if since > IDLE || taken_back {
                m.marker.hide();
                m.shown = false;
                if taken_back {
                    m.last = None;
                }
            }
        }
    }
}

/// Répétition d'une touche tenue enfoncée, quand le système ne la fait pas.
struct Repeat {
    /// Contrôleur et code physique de la touche.
    id: (usize, String),
    held: Held,
    next: Instant,
}

/// Délai avant la première répétition, puis entre deux.
const REPEAT_DELAY: Duration = Duration::from_millis(500);
const REPEAT_INTERVAL: Duration = Duration::from_millis(33);
/// Contrôle impossible (autorisation manquante sous macOS) : nouvel essai
/// après ce délai, pour reprendre dès qu'elle est accordée.
const INJECTOR_RETRY: Duration = Duration::from_secs(2);

fn input_loop(
    rx: std::sync::mpsc::Receiver<Input>,
    geometry: Arc<Mutex<Option<Geometry>>>,
    output: mpsc::UnboundedSender<PeerMsg>,
    marker: std::sync::mpsc::Sender<MarkerEvent>,
) {
    use std::sync::mpsc::RecvTimeoutError;

    let open = || Injector::new().map_err(|e| format!("contrôle de la souris et du clavier impossible : {e}"));
    let mut injector = open().map_err(|e| host_error(&output, e)).ok();
    let mut tried = Instant::now();
    // Touches enfoncées, par contrôleur et code physique : la touche relâchée
    // est celle qui a été pressée, même si les modificateurs ont changé
    // entre-temps.
    let mut keys: HashMap<(usize, String), Held> = HashMap::new();
    let mut buttons: Vec<(usize, Button)> = Vec::new();
    let mut repeat: Option<Repeat> = None;
    // Contrôleurs dont la flèche n'est pas montrée.
    let mut hidden: HashSet<usize> = HashSet::new();

    loop {
        let input = match &repeat {
            Some(r) => rx.recv_timeout(r.next.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        synkeus_system::follow_input_desktop();
        if injector.is_none() && tried.elapsed() >= INJECTOR_RETRY {
            injector = open().ok();
            tried = Instant::now();
        }
        let (slot, msg) = match input {
            Ok(Input::Event(slot, msg)) => (slot, msg),
            Ok(Input::Arrow(slot, name)) => {
                match name {
                    Some(name) => {
                        hidden.remove(&slot);
                        let _ = marker.send(MarkerEvent::Name(slot, name));
                    }
                    None => drop(hidden.insert(slot)),
                }
                continue;
            }
            Ok(Input::Leave(slot)) => {
                let _ = marker.send(MarkerEvent::Leave(slot));
                hidden.remove(&slot);
                repeat = repeat.filter(|r| r.id.0 != slot);
                let gone = keys.extract_if(|(s, _), _| *s == slot).map(|(_, k)| k).collect();
                let released = buttons.extract_if(.., |(s, _)| *s == slot).map(|(_, b)| b).collect();
                release_all(injector.as_mut(), gone, released);
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {
                if let (Some(r), Some(i)) = (&mut repeat, &mut injector) {
                    let _ = i.press(r.held, true);
                    r.next = Instant::now() + REPEAT_INTERVAL;
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let Some(injector) = &mut injector else { continue };
        let result = match msg {
            PeerMsg::MouseMove { x, y } => {
                let Some(g) = *geometry.lock().unwrap_or_else(|e| e.into_inner()) else {
                    continue;
                };
                let px = g.x + (x.clamp(0.0, 1.0) * (g.width.saturating_sub(1)) as f32).round() as i32;
                let py = g.y + (y.clamp(0.0, 1.0) * (g.height.saturating_sub(1)) as f32).round() as i32;
                let moved = injector.move_to(px, py);
                if !hidden.contains(&slot) {
                    let _ = marker.send(MarkerEvent::Move(slot, px, py));
                }
                moved
            }
            PeerMsg::MouseButton { button, down } => {
                let b = match button {
                    MouseButton::Left => Button::Left,
                    MouseButton::Middle => Button::Middle,
                    MouseButton::Right => Button::Right,
                };
                if down {
                    if !hidden.contains(&slot) {
                        let _ = marker.send(MarkerEvent::Click(slot));
                    }
                    buttons.push((slot, b));
                } else {
                    buttons.retain(|x| *x != (slot, b));
                }
                injector.button(b, down)
            }
            PeerMsg::Wheel { dx, dy } => injector.wheel(dx.clamp(-20, 20), dy.clamp(-20, 20)),
            // Combinaison réservée par Windows, qui ignore des frappes simulées.
            PeerMsg::Key { key, down: true, .. } if key == "Delete" && injector.control_alt() => {
                match synkeus_system::secure_attention() {
                    Some(Err(e)) => {
                        tracing::info!("Ctrl+Alt+Suppr : {e}");
                        host_error(
                            &output,
                            "Ctrl+Alt+Suppr demande le service système de SynKeus sur cet ordinateur (Réglages → Service)."
                                .into(),
                        );
                        continue;
                    }
                    _ => continue,
                }
            }
            PeerMsg::Key { key, code, down: true } => {
                let id = (slot, code);
                // Une répétition ne doit ni changer la touche mémorisée, ni
                // compter deux fois un modificateur.
                let (held, again) = match keys.get(&id) {
                    Some(held) => (*held, true),
                    None => match injector.resolve(&key) {
                        Some(held) => (held, false),
                        None => continue,
                    },
                };
                keys.insert(id.clone(), held);
                if !SYSTEM_REPEATS && !held.is_modifier() {
                    repeat = Some(Repeat {
                        id,
                        held,
                        next: Instant::now() + REPEAT_DELAY,
                    });
                }
                injector.press(held, again)
            }
            PeerMsg::Key { code, down: false, .. } => {
                let id = (slot, code);
                repeat = repeat.filter(|r| r.id != id);
                match keys.remove(&id) {
                    Some(held) => injector.release(held),
                    None => continue,
                }
            }
            _ => continue,
        };
        if let Err(e) = result {
            tracing::debug!("injection : {e}");
        }
    }

    // Fin de session : rien ne doit rester enfoncé.
    release_all(
        injector.as_mut(),
        keys.into_values().collect(),
        buttons.into_iter().map(|(_, b)| b).collect(),
    );
}

fn release_all(injector: Option<&mut Injector>, keys: Vec<Held>, buttons: Vec<Button>) {
    let Some(injector) = injector else { return };
    for k in keys {
        let _ = injector.release(k);
    }
    for b in buttons {
        let _ = injector.button(b, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_screens_assembled() {
        let g = |x, y, width, height| Geometry { x, y, width, height };
        // Écran principal 200×100 à (0, 0), second 100×50 à sa gauche, plus bas.
        let left = g(-100, 30, 100, 50);
        let main = g(0, 0, 200, 100);
        let bounds = bounding([main, left].into_iter());
        assert_eq!(bounds, g(-100, 0, 300, 100));
        let red = image::Rgba([255, 0, 0, 255]);
        let blue = image::Rgba([0, 0, 255, 255]);
        // Le premier à l'échelle 2 (haute densité), le second à l'échelle 1 : agrandi.
        let images = [
            (image::RgbaImage::from_pixel(400, 200, red), main),
            (image::RgbaImage::from_pixel(100, 50, blue), left),
        ];
        let out = assemble(&images, bounds);
        assert_eq!(out.dimensions(), (600, 200));
        assert_eq!(*out.get_pixel(10, 10), image::Rgba([0, 0, 0, 255])); // vide : noir
        assert_eq!(*out.get_pixel(100, 100), blue);
        assert_eq!(*out.get_pixel(300, 100), red);
        assert_eq!(*out.get_pixel(599, 199), red);
        assert_eq!(bounding(std::iter::empty()).width, 0);
    }

    #[test]
    fn jpeg_and_scaling() {
        let img = image::RgbaImage::from_pixel(3000, 1000, image::Rgba([10, 200, 30, 255]));
        let scaled = scale(&img, 1920, false);
        assert_eq!(scaled.dimensions(), (1920, 640));
        let frame = jpeg(&scaled, 70);
        assert_eq!(frame[0], BIN_FRAME_JPEG);
        let decoded = image::load_from_memory(&frame[1..]).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (1920, 640));
        // Dimensions impaires : rognées d'un pixel pour le H.264.
        let odd = image::RgbaImage::new(801, 601);
        assert_eq!(scale(&odd, 1920, true).dimensions(), (800, 600));
        assert!(matches!(scale(&odd, 1920, false), Cow::Borrowed(_)));
    }

    #[test]
    fn h264_frames() {
        let mut enc = H264::new((320, 240), 15, 0).unwrap();
        let img = image::RgbaImage::from_fn(320, 240, |x, y| image::Rgba([x as u8, y as u8, 128, 255]));
        let first = enc.encode(&img).unwrap().unwrap();
        assert_eq!(first[0], BIN_FRAME_H264);
        assert_eq!(first[1], H264_KEYFRAME, "la première image est une image clé");
        assert_eq!(&first[2..6], &0u32.to_be_bytes());
        let second = enc.encode(&img).unwrap().unwrap();
        assert_eq!(second[1], 0, "puis des images P");
        assert_eq!(&second[2..6], &1u32.to_be_bytes());
        enc.force_keyframe();
        let third = enc.encode(&img).unwrap().unwrap();
        assert_eq!(third[1], H264_KEYFRAME, "image clé à la demande");
    }
}
