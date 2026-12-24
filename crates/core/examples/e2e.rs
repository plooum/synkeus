//! Test de bout en bout : deux clients (hôte et contrôleur) sur un serveur réel.
//!
//! ```text
//! cargo run -p synkeus-core --example e2e -- <adresse du serveur> <prompt|unattended> [image.jpg] [texte à taper]
//! ```
//!
//! L'hôte partage l'écran de `DISPLAY` : lancez-le dans un écran virtuel
//! (Xvfb) pour ne pas déplacer votre propre souris. Avec `SYNKEUS_E2E_H264=1`,
//! le contrôleur annonce qu'il décode le H.264 : le test décode alors le flux.

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use synkeus_core::{Core, Event, format_id};
use synkeus_proto::{BIN_FRAME_H264, BIN_FRAME_JPEG, H264_KEYFRAME, MouseButton, PeerMsg, Role};

/// Images reçues par le contrôleur, décodées comme le ferait l'interface.
#[derive(Default)]
struct Video {
    jpeg: usize,
    h264: usize,
    keys: usize,
    errors: usize,
    last: Option<image::RgbImage>,
}

fn on_frame(video: &Mutex<Video>, decoder: &Mutex<Decoder>, f: &[u8]) {
    let mut v = video.lock().unwrap();
    match f.first() {
        Some(&BIN_FRAME_JPEG) => match image::load_from_memory(&f[1..]) {
            Ok(img) => {
                v.jpeg += 1;
                v.last = Some(img.to_rgb8());
            }
            Err(_) => v.errors += 1,
        },
        Some(&BIN_FRAME_H264) if f.len() > 6 => {
            v.h264 += 1;
            // Enregistrement du flux brut, pour rejouer le décodage ailleurs.
            if let Ok(path) = std::env::var("SYNKEUS_E2E_DUMP") {
                use std::io::Write;
                let mut file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .unwrap();
                file.write_all(&(f.len() as u32).to_be_bytes()).unwrap();
                file.write_all(f).unwrap();
            }
            if f[1] & H264_KEYFRAME != 0 {
                v.keys += 1;
            }
            match decoder.lock().unwrap().decode(&f[6..]) {
                Ok(Some(yuv)) => {
                    let (w, h) = yuv.dimensions();
                    let mut rgb = vec![0; w * h * 3];
                    yuv.write_rgb8(&mut rgb);
                    v.last = image::RgbImage::from_raw(w as u32, h as u32, rgb);
                }
                Ok(None) => {}
                Err(_) => v.errors += 1,
            }
        }
        _ => v.errors += 1,
    }
}

/// Attend qu'une condition sur les images reçues soit vraie.
fn wait_video(video: &Mutex<Video>, what: &str, secs: u64, pred: impl Fn(&Video) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !pred(&video.lock().unwrap()) {
        assert!(Instant::now() < deadline, "délai dépassé en attendant : {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

type Rx = mpsc::Receiver<(&'static str, Event)>;

fn wait(rx: &Rx, what: &str, mut pred: impl FnMut(&'static str, &Event) -> bool) -> Event {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok((who, e)) => {
                println!("  [{who}] {e:?}");
                if pred(who, &e) {
                    return e;
                }
            }
            Err(_) => panic!("délai dépassé en attendant : {what}"),
        }
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter("warn").init();
    let args: Vec<String> = std::env::args().collect();
    let server = args.get(1).expect("adresse du serveur").clone();
    let mode = args.get(2).map(String::as_str).unwrap_or("prompt").to_string();
    let image_path = args.get(3).cloned();
    let to_type = args.get(4).cloned();

    let base = std::env::temp_dir().join(format!("synkeus-e2e-{}", std::process::id()));
    let (tx, rx) = mpsc::channel();
    let h264 = std::env::var("SYNKEUS_E2E_H264").is_ok_and(|v| v == "1");
    let video = Arc::new(Mutex::new(Video::default()));
    let decoder = Mutex::new(Decoder::new()?);

    let t = tx.clone();
    let host = Core::start(base.join("hote"), move |e| drop(t.send(("hôte", e))), |_| {})?;
    let t = tx.clone();
    let viewer = Core::start(base.join("controleur"), move |e| drop(t.send(("contrôleur", e))), {
        let video = video.clone();
        move |f| on_frame(&video, &decoder, &f)
    })?;
    if h264 {
        viewer.set_video_decoders(vec!["h264".into()]);
    }

    for (core, dir) in [(&host, "hote-recus"), (&viewer, "controleur-recus")] {
        let dir = base.join(dir).to_string_lossy().into_owned();
        core.update_config(|c| {
            c.server_address = server.clone();
            c.download_dir = dir;
        })?;
        core.connect_server();
    }

    // Certificat auto-signé : chaque client l'approuve (une seule fois).
    let mut ids = (None, None);
    while ids.0.is_none() || ids.1.is_none() {
        match wait(&rx, "inscription", |_, e| {
            matches!(e, Event::Registered { .. } | Event::CertificateUntrusted { .. })
        }) {
            Event::CertificateUntrusted { fingerprint, .. } => {
                println!("→ approbation du certificat {fingerprint}");
                // On ne sait pas quel client l'a demandé : les deux approuvent.
                for core in [&host, &viewer] {
                    if core.snapshot().my_id.is_none() && core.config().trusted_certificates.is_empty() {
                        core.trust_certificate(&fingerprint)?;
                    }
                }
            }
            Event::Registered { id } => {
                if host.snapshot().my_id.as_deref() == Some(id.as_str()) && ids.0.is_none() {
                    ids.0 = Some(id);
                } else if viewer.snapshot().my_id.as_deref() == Some(id.as_str()) {
                    ids.1 = Some(id);
                }
            }
            _ => unreachable!(),
        }
    }
    let host_id = ids.0.unwrap();
    println!(
        "→ hôte {}, contrôleur {}",
        format_id(&host_id),
        format_id(ids.1.as_deref().unwrap())
    );

    if mode == "unattended" {
        host.set_unattended(true, Some("motdepasse-test"))?;
        viewer.request_session(&host_id, Some("mauvais-mot".into()));
        wait(
            &rx,
            "refus pour mot de passe incorrect",
            |_, e| matches!(e, Event::ConnectRefused { message } if message.contains("incorrect")),
        );
        std::thread::sleep(Duration::from_millis(2100));
        viewer.request_session(&host_id, Some("motdepasse-test".into()));
    } else {
        viewer.request_session(&format_id(&host_id), None);
        let Event::IncomingRequest { request_id, sas, .. } = wait(&rx, "demande entrante", |_, e| {
            matches!(e, Event::IncomingRequest { .. })
        }) else {
            unreachable!()
        };
        assert_eq!(
            viewer.snapshot().outgoing_sas.as_deref(),
            Some(sas.as_str()),
            "codes de sécurité"
        );
        println!("→ code de sécurité identique des deux côtés : {sas}");
        println!("→ l'hôte accepte la demande {request_id}");
        host.respond(request_id, true);
    }
    wait(&rx, "session côté contrôleur", |who, e| {
        who == "contrôleur" && matches!(e, Event::SessionStarted { role: Role::Viewer, .. })
    });
    wait(&rx, "dimensions de l'écran", |_, e| {
        matches!(e, Event::ScreenInfo { .. })
    });
    if let Event::CursorShape { width, height, .. } = wait(&rx, "forme du curseur de l'hôte", |who, e| {
        who == "contrôleur" && matches!(e, Event::CursorShape { .. })
    }) {
        println!("→ forme du curseur de l'hôte reçue : {width} × {height}");
    }
    if let Event::Cursor { x, y, .. } = wait(&rx, "position du curseur de l'hôte", |who, e| {
        who == "contrôleur" && matches!(e, Event::Cursor { visible: true, shape, .. } if *shape != 0)
    }) {
        println!("→ curseur de l'hôte en ({x:.2}, {y:.2})");
    }
    let sas = |c: &Core| c.snapshot().session.map(|s| s.sas);
    assert!(
        sas(&viewer).is_some() && sas(&viewer) == sas(&host),
        "même code de session"
    );
    println!("→ session chiffrée de bout en bout, code {}", sas(&viewer).unwrap());

    wait_video(&video, "première image", 10, |v| v.last.is_some());
    if h264 {
        wait_video(&video, "images H.264", 10, |v| v.keys >= 1 && v.h264 >= 3);
        let keys = video.lock().unwrap().keys;
        viewer.request_keyframe();
        wait_video(&video, "image clé demandée", 5, |v| v.keys > keys);
    }
    {
        let v = video.lock().unwrap();
        let img = v.last.as_ref().unwrap();
        println!(
            "→ images reçues : {} JPEG, {} H.264 dont {} clés, {} illisibles ; dernière : {} x {}",
            v.jpeg,
            v.h264,
            v.keys,
            v.errors,
            img.width(),
            img.height()
        );
        assert_eq!(v.errors, 0, "images illisibles");
        assert!(!h264 || v.h264 > 0, "aucune image H.264");
    }

    // Chat dans les deux sens.
    viewer.send_chat("Bonjour depuis le contrôleur !");
    wait(&rx, "message reçu par l'hôte", |who, e| {
        who == "hôte"
            && matches!(e, Event::ChatMessage { from_me: false, text, .. } if text == "Bonjour depuis le contrôleur !")
    });
    host.send_chat("Bien reçu, je vous laisse la main.");
    wait(&rx, "message reçu par le contrôleur", |who, e| {
        who == "contrôleur" && matches!(e, Event::ChatMessage { from_me: false, .. })
    });

    // Fichiers dans les deux sens : 20 Mo vers l'hôte, un petit fichier au nom accentué vers le contrôleur.
    std::fs::create_dir_all(&base)?;
    let big: Vec<u8> = (0..20 * 1024 * 1024u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
        .collect();
    let big_path = base.join("gros fichier.bin");
    std::fs::write(&big_path, &big)?;
    let small_path = base.join("rapport été.txt");
    std::fs::write(&small_path, "Contenu du rapport\n")?;
    let started = Instant::now();
    viewer.send_file(big_path);
    host.send_file(small_path);
    let mut received = Vec::new();
    while received.len() < 2 {
        if let Event::TransferDone {
            incoming: true, path, ..
        } = wait(&rx, "fichiers reçus", |_, e| {
            matches!(
                e,
                Event::TransferDone { incoming: true, .. } | Event::TransferFailed { .. }
            )
        }) {
            received.push(path);
        } else {
            panic!("transfert échoué");
        }
    }
    for path in &received {
        let data = std::fs::read(path)?;
        let expected: &[u8] = if path.ends_with(".bin") {
            &big
        } else {
            b"Contenu du rapport\n"
        };
        assert_eq!(data, expected, "contenu différent : {path}");
    }
    println!(
        "→ fichiers reçus et vérifiés en {:.1} s : {received:?}",
        started.elapsed().as_secs_f32()
    );

    // Annulation par le destinataire pendant un gros transfert.
    let huge_path = base.join("très gros.bin");
    std::fs::write(&huge_path, vec![7u8; 400 * 1024 * 1024])?;
    viewer.send_file(huge_path);
    let Event::TransferProgress { id, .. } = wait(&rx, "progression de la réception", |who, e| {
        who == "hôte" && matches!(e, Event::TransferProgress { incoming: true, .. })
    }) else {
        unreachable!()
    };
    host.cancel_transfer(id, true);
    wait(&rx, "annulation vue par l'expéditeur", |who, e| {
        who == "contrôleur" && matches!(e, Event::TransferFailed { incoming: false, .. })
    });
    let leftovers: Vec<_> = std::fs::read_dir(base.join("hote-recus"))?
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("très gros"))
        .collect();
    assert!(leftovers.is_empty(), "fichiers partiels restants : {leftovers:?}");
    println!("→ transfert annulé par le destinataire, aucun fichier partiel restant");

    viewer.send_input(PeerMsg::MouseMove { x: 0.25, y: 0.2 });
    if let Some(text) = to_type {
        viewer.send_input(PeerMsg::MouseButton {
            button: MouseButton::Left,
            down: true,
        });
        viewer.send_input(PeerMsg::MouseButton {
            button: MouseButton::Left,
            down: false,
        });
        std::thread::sleep(Duration::from_millis(300));
        for c in text.chars() {
            let key = if c == '\n' { "Enter".to_string() } else { c.to_string() };
            viewer.send_input(PeerMsg::Key {
                key: key.clone(),
                code: format!("k{c}"),
                down: true,
            });
            viewer.send_input(PeerMsg::Key {
                key,
                code: format!("k{c}"),
                down: false,
            });
        }
        println!("→ texte tapé : {text:?}");
    }
    std::thread::sleep(Duration::from_millis(1500));

    if let Some(path) = image_path {
        // Dernière image, après les entrées clavier et souris.
        std::thread::sleep(Duration::from_secs(3));
        video.lock().unwrap().last.as_ref().unwrap().save(&path)?;
        println!("→ image enregistrée dans {path}");
    }

    viewer.end_session();
    wait(&rx, "fin de session côté hôte", |who, e| {
        who == "hôte" && matches!(e, Event::SessionEnded { .. })
    });
    println!("RÉUSSI ({mode})");
    std::fs::remove_dir_all(base).ok();
    Ok(())
}
