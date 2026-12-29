//! Essai sur un vrai bureau Windows ou macOS, à travers un serveur réel : le
//! pointeur va où on l'envoie, le texte arrive dans un éditeur (accents, AltGr,
//! touche tenue enfoncée, raccourcis), l'image revient.
//!
//! ```text
//! cargo run -p synkeus-core --example bureau -- <serveur>
//! cargo run -p synkeus-core --example bureau -- <serveur> <numéro> <mot de passe>
//! ```
//!
//! `-- <serveur> --reglages <fichier>` prépare les réglages du service système
//! (certificat du serveur, mot de passe), comme le fait l'application.
//!
//! Avec un numéro, l'hôte est un autre programme de cet ordinateur (le service
//! système) : l'essai comprend alors Ctrl+Alt+Suppr sous Windows. Il prend la
//! souris et ouvre un éditeur : à lancer sur une machine de test. Les images
//! reçues sont enregistrées dans `SYNKEUS_BUREAU_IMAGES`.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use synkeus_core::{Core, Event};
use synkeus_proto::{BIN_FRAME_H264, BIN_FRAME_JPEG, PeerMsg};

const PASSWORD: &str = "motdepasse-test";
const MAC: bool = cfg!(target_os = "macos");

type Image = Arc<Mutex<Option<image::RgbImage>>>;

struct Test {
    viewer: Core,
    rx: mpsc::Receiver<Event>,
    image: Image,
    images: Option<PathBuf>,
    /// Erreurs signalées par l'hôte.
    /// Dernière forme de curseur reçue.
    shape: Option<(u32, u32)>,
    errors: Vec<String>,
    failures: Vec<String>,
}

impl Test {
    fn event<T>(&mut self, what: &str, secs: u64, mut pick: impl FnMut(&Event) -> Option<T>) -> Option<T> {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while let Ok(e) = self.rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            match &e {
                Event::CursorShape { width, height, .. } => self.shape = Some((*width, *height)),
                Event::CertificateUntrusted { fingerprint, .. } => {
                    self.viewer.trust_certificate(fingerprint).expect("certificat");
                }
                Event::HostError { message } => {
                    println!("  hôte : {message}");
                    self.errors.push(message.clone());
                }
                Event::ConnectRefused { message } => println!("  refus : {message}"),
                _ => {}
            }
            if let Some(v) = pick(&e) {
                return Some(v);
            }
        }
        println!("  (délai dépassé : {what})");
        None
    }

    fn check(&mut self, what: &str, ok: bool, detail: String) {
        println!("{} {what} : {detail}", if ok { "OK    " } else { "ÉCHEC " });
        if !ok {
            self.failures.push(format!("{what} : {detail}"));
        }
    }

    fn key(&self, key: &str, code: &str, down: bool) {
        self.viewer.send_input(PeerMsg::Key {
            key: key.into(),
            code: code.into(),
            down,
        });
        std::thread::sleep(Duration::from_millis(15));
    }

    fn tap(&self, key: &str) {
        self.key(key, &format!("code-{key}"), true);
        self.key(key, &format!("code-{key}"), false);
    }

    /// Comme un clavier : Maj enfoncée pour une majuscule.
    fn type_text(&self, text: &str) {
        for c in text.chars() {
            let shift = c.is_uppercase();
            if shift {
                self.key("Shift", "ShiftLeft", true);
            }
            self.tap(&c.to_string());
            if shift {
                self.key("Shift", "ShiftLeft", false);
            }
        }
    }

    fn shortcut(&self, key: &str) {
        let modifier = if MAC { "Meta" } else { "Control" };
        self.key(modifier, "ControlLeft", true);
        self.tap(key);
        self.key(modifier, "ControlLeft", false);
        std::thread::sleep(Duration::from_millis(500));
    }

    fn snapshot(&self, name: &str) -> Option<image::RgbImage> {
        let img = self.image.lock().unwrap().clone()?;
        if let Some(dir) = &self.images {
            std::fs::create_dir_all(dir).expect("dossier des images");
            img.save(dir.join(format!("{name}.jpg"))).expect("enregistrement");
        }
        Some(img)
    }

    fn pointer(&mut self) {
        for (x, y) in [(0.1, 0.15), (0.9, 0.2), (0.82, 0.8), (0.5, 0.5)] {
            self.viewer.send_input(PeerMsg::MouseMove { x, y });
            let mut last = None;
            let ok = self
                .event("curseur", 5, |e| match e {
                    Event::Cursor { x: cx, y: cy, .. } => {
                        last = Some((*cx, *cy));
                        ((cx - x).abs() < 0.004 && (cy - y).abs() < 0.004).then_some(())
                    }
                    _ => None,
                })
                .is_some();
            self.check("pointeur", ok, format!("envoyé en ({x}, {y}), vu en {last:?}"));
        }
    }

    /// Un second contrôleur : chacun a sa flèche sur l'écran de l'hôte (qui est
    /// ce programme), à l'endroit qu'il montre.
    fn arrows(
        &mut self,
        base: &std::path::Path,
        setup: &dyn Fn(&Core) -> anyhow::Result<()>,
        host: &str,
        password: &str,
    ) -> anyhow::Result<()> {
        let (tx, rx) = mpsc::channel();
        let second = Core::start(base.join("second"), move |e| drop(tx.send(e)), |_| {})?;
        setup(&second)?;
        loop {
            match rx.recv_timeout(Duration::from_secs(20))? {
                Event::CertificateUntrusted { fingerprint, .. } => second.trust_certificate(&fingerprint)?,
                Event::Registered { .. } => second.request_session(host, Some(password.into())),
                Event::SessionStarted { .. } => break,
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_secs(1));
        let monitors = xcap::Monitor::all()?;
        let (w, h) = (monitors[0].width()? as f32, monitors[0].height()? as f32);
        let targets = [(0.25f32, 0.3f32), (0.7, 0.6)];
        for (core, (x, y)) in [&self.viewer, &second].into_iter().zip(targets) {
            core.send_input(PeerMsg::MouseMove { x, y });
        }
        std::thread::sleep(Duration::from_millis(1000));
        let windows = own_windows()?;
        for (x, y) in targets {
            let (px, py) = ((x * w) as i32, (y * h) as i32);
            // La pointe est dans la fenêtre de la flèche.
            let shown = windows
                .iter()
                .any(|(wx, wy, ww, wh)| (wx - 2..=wx + ww).contains(&px) && (wy - 2..=wy + wh).contains(&py));
            self.check(
                "flèche",
                shown,
                format!("attendue en ({px}, {py}), fenêtres {windows:?}"),
            );
        }
        second.end_session();
        // Une flèche disparaît avec son contrôleur, l'autre après 3 s.
        std::thread::sleep(Duration::from_secs(5));
        let left = own_windows()?.len();
        self.check("flèches cachées ensuite", left == 0, format!("{left} fenêtre(s)"));
        Ok(())
    }

    /// Le curseur est transmis à part : dessiné aussi dans l'image, il
    /// apparaîtrait en double. De même pour les flèches des contrôleurs.
    fn cursor_not_in_image(&mut self) {
        let spots = [(0.15f32, 0.72f32), (0.3, 0.68), (0.15, 0.6)];
        let mut images = Vec::new();
        for (x, y) in spots {
            self.viewer.send_input(PeerMsg::MouseMove { x, y });
            std::thread::sleep(Duration::from_millis(1200));
            images.extend(self.snapshot(&format!("curseur-{}", images.len())));
        }
        self.check("images du curseur", images.len() == spots.len(), String::new());
        for (i, img) in images.iter().enumerate() {
            let (x, y) = spots[i];
            let other = &images[(i + 1) % images.len()];
            let (px, py) = ((x * img.width() as f32) as u32, (y * img.height() as f32) as u32);
            let changed = (px - 4..px + 20)
                .flat_map(|x| (py - 4..py + 20).map(move |y| (x, y)))
                .filter(|&(x, y)| {
                    let (a, b) = (img.get_pixel(x, y).0, other.get_pixel(x, y).0);
                    a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 60)
                })
                .count();
            self.check(
                "curseur absent de l'image",
                changed < 15,
                format!("en ({px}, {py}), {changed} pixels changés"),
            );
        }
    }

    fn typing(&mut self) {
        let file = std::env::temp_dir().join("synkeus-bureau.txt");
        std::fs::write(&file, "").expect("fichier d'essai");
        let mut editor = if MAC {
            let mut c = Command::new("open");
            c.args(["-a", "TextEdit"]).arg(&file);
            c
        } else {
            let mut c = Command::new("cmd");
            c.args(["/c", "start", "/max", "notepad.exe"]).arg(&file);
            c
        };
        editor.status().expect("éditeur");
        std::thread::sleep(Duration::from_secs(6));
        self.snapshot("editeur");

        let expected = "Bonjour, Zoé ! à@ù {1+2=3} € ~#";
        self.type_text(expected);
        // Verr. Maj enclenchée chez le contrôleur seul : majuscules sans Maj,
        // et minuscule avec.
        for c in " VERR 12 ".chars() {
            self.tap(&c.to_string());
        }
        self.key("Shift", "ShiftLeft", true);
        self.tap("a");
        self.tap("B");
        self.key("Shift", "ShiftLeft", false);
        self.tap("c");
        let expected = format!("{expected} VERR 12 aBc");
        self.tap("Enter");
        // Touche tenue enfoncée : répétée, comme sur un vrai clavier.
        self.key("x", "KeyX", true);
        std::thread::sleep(Duration::from_millis(1500));
        self.key("x", "KeyX", false);
        std::thread::sleep(Duration::from_millis(500));
        self.shortcut("a");
        self.shortcut("c");
        self.snapshot("texte");
        let output = if MAC {
            Command::new("pbpaste").env("LC_ALL", "en_US.UTF-8").output()
        } else {
            Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-Command",
                    "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Get-Clipboard",
                ])
                .output()
        };
        let text = String::from_utf8_lossy(&output.expect("presse-papier").stdout).into_owned();
        let mut lines = text.lines();
        let first = lines.next().unwrap_or_default();
        self.check("texte", first == expected, format!("tapé {expected:?}, lu {first:?}"));
        let held = lines.next().unwrap_or_default();
        let repeated = held.len() >= 10 && held.chars().all(|c| c == 'x');
        self.check("touche tenue 1,5 s", repeated, format!("{held:?}"));
    }

    fn secure_attention(&mut self, service: bool) {
        let before = self.snapshot("avant-ctrl-alt-suppr");
        self.errors.clear();
        self.key("Control", "ControlLeft", true);
        self.key("Alt", "AltLeft", true);
        self.tap("Delete");
        self.key("Alt", "AltLeft", false);
        self.key("Control", "ControlLeft", false);
        self.event::<()>("réaction à Ctrl+Alt+Suppr", 6, |_| None);
        let after = self.snapshot("ctrl-alt-suppr");
        if service {
            let changed = match (&before, &after) {
                (Some(a), Some(b)) if a.dimensions() == b.dimensions() => {
                    let n = a
                        .pixels()
                        .zip(b.pixels())
                        .filter(|(a, b)| a.0.iter().zip(&b.0).any(|(a, b)| a.abs_diff(*b) > 24))
                        .count();
                    n as f32 / (a.width() * a.height()) as f32
                }
                _ => 1.0,
            };
            let errors = self.errors.clone();
            self.check(
                "Ctrl+Alt+Suppr",
                changed > 0.3 && errors.is_empty(),
                format!("{:.0} % de l'écran a changé, erreurs {errors:?}", changed * 100.0),
            );
            self.tap("Escape");
            std::thread::sleep(Duration::from_secs(2));
        } else {
            let errors = self.errors.clone();
            self.check(
                "Ctrl+Alt+Suppr sans service",
                errors.iter().any(|e| e.contains("service système")),
                format!("message {errors:?}"),
            );
        }
    }
}

fn run() -> anyhow::Result<bool> {
    let args: Vec<String> = std::env::args().collect();
    let server = args.get(1).expect("adresse du serveur").clone();
    let settings = args.get(2).filter(|a| *a == "--reglages").and(args.get(3).cloned());
    let remote = args
        .get(2)
        .cloned()
        .zip(args.get(3).cloned())
        .filter(|_| settings.is_none());
    println!("autorisations : {:?}", synkeus_system::permissions(false));

    let base = std::env::temp_dir().join(format!("synkeus-bureau-{}", std::process::id()));
    let setup = |core: &Core| -> anyhow::Result<()> {
        core.update_config(|c| {
            c.server_address = server.clone();
            c.share_clipboard = false;
        })?;
        core.connect_server();
        Ok(())
    };

    // Hôte dans ce programme, sauf si un autre est désigné.
    let mut host = None;
    let (id, password) = match remote {
        Some(r) => r,
        None => {
            let (tx, rx) = mpsc::channel();
            let core = Core::start(base.join("hote"), move |e| drop(tx.send(e)), |_| {})?;
            setup(&core)?;
            let id = loop {
                match rx.recv_timeout(Duration::from_secs(20))? {
                    Event::CertificateUntrusted { fingerprint, .. } => core.trust_certificate(&fingerprint)?,
                    Event::Registered { id } => break id,
                    _ => {}
                }
            };
            core.set_unattended(true, Some(PASSWORD))?;
            if let Some(file) = settings {
                std::fs::write(&file, serde_json::to_vec(&core.config())?)?;
                println!("réglages enregistrés dans {file} ; mot de passe : {PASSWORD}");
                std::fs::remove_dir_all(base).ok();
                return Ok(true);
            }
            host = Some(core);
            (id, PASSWORD.to_string())
        }
    };
    let service = host.is_none();

    let (tx, rx) = mpsc::channel();
    let image = Image::default();
    let decoder = Mutex::new(Decoder::new()?);
    let viewer = Core::start(base.join("controleur"), move |e| drop(tx.send(e)), {
        let image = image.clone();
        move |f| match f.first() {
            Some(&BIN_FRAME_JPEG) => {
                *image.lock().unwrap() = image::load_from_memory(&f[1..]).ok().map(|i| i.to_rgb8());
            }
            Some(&BIN_FRAME_H264) if f.len() > 6 => {
                if let Ok(Some(yuv)) = decoder.lock().unwrap().decode(&f[6..]) {
                    let (w, h) = yuv.dimensions();
                    let mut rgb = vec![0; w * h * 3];
                    yuv.write_rgb8(&mut rgb);
                    *image.lock().unwrap() = image::RgbImage::from_raw(w as u32, h as u32, rgb);
                }
            }
            _ => {}
        }
    })?;
    viewer.set_video_decoders(vec!["h264".into()]);
    setup(&viewer)?;
    let mut t = Test {
        viewer,
        rx,
        image,
        images: std::env::var_os("SYNKEUS_BUREAU_IMAGES").map(PathBuf::from),
        shape: None,
        errors: Vec::new(),
        failures: Vec::new(),
    };
    let registered = t.event("inscription", 20, |e| {
        matches!(e, Event::Registered { .. }).then_some(())
    });
    anyhow::ensure!(registered.is_some(), "contrôleur non inscrit");
    t.viewer.request_session(&id, Some(password.clone()));
    let screen = t.event("écran", 20, |e| match e {
        Event::ScreenInfo { width, height, os } => Some((*width, *height, os.clone())),
        _ => None,
    });
    anyhow::ensure!(screen.is_some(), "pas de session, ou pas d'image");
    println!("écran : {screen:?}");

    std::thread::sleep(Duration::from_secs(3));
    let received = t.snapshot("bureau");
    // Un écran tout noir trahit une capture qui échoue sans le dire.
    let lit = received.is_some_and(|i| i.pixels().any(|p| p.0.iter().any(|c| *c > 40)));
    t.check("image", lit, "première image".into());
    // Le premier mouvement fait apparaître le curseur, s'il n'y a pas de souris.
    t.viewer.send_input(PeerMsg::MouseMove { x: 0.4, y: 0.4 });
    // Envoyée une fois par forme, parfois avant même la taille de l'écran.
    let shape = t.shape.or_else(|| {
        t.event("forme du curseur", 10, |e| match e {
            Event::CursorShape { width, height, .. } => Some((*width, *height)),
            _ => None,
        })
    });
    t.check("forme du curseur", shape.is_some(), format!("{shape:?}"));
    t.pointer();
    t.cursor_not_in_image();
    if !service && (MAC || cfg!(windows)) {
        t.arrows(&base, &setup, &id, &password)?;
    }
    if MAC || cfg!(windows) {
        t.typing();
    }
    if cfg!(windows) {
        t.secure_attention(service);
    }

    t.viewer.end_session();
    std::thread::sleep(Duration::from_secs(1));
    drop(host);
    std::fs::remove_dir_all(base).ok();
    println!("{} échec(s)", t.failures.len());
    Ok(t.failures.is_empty())
}

/// Place et taille des fenêtres de ce programme. Sous macOS, xcap passe sous
/// silence celles qui sont exclues des captures, comme les flèches.
fn own_windows() -> anyhow::Result<Vec<(i32, i32, i32, i32)>> {
    #[cfg(target_os = "macos")]
    return Ok(synkeus_system::macos::own_windows());
    #[cfg(not(target_os = "macos"))]
    xcap::Window::all()?
        .iter()
        .filter(|w| w.pid().is_ok_and(|p| p == std::process::id()))
        .map(|w| Ok((w.x()?, w.y()?, w.width()? as i32, w.height()? as i32)))
        .collect()
}

fn main() {
    synkeus_system::init_process();
    tracing_subscriber::fmt().with_env_filter("info").init();
    std::process::exit(synkeus_system::run_headless(|| match run() {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => {
            println!("ÉCHEC : {e:#}");
            2
        }
    }));
}
