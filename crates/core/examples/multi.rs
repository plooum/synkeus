//! Test de bout en bout à plusieurs contrôleurs : un hôte, deux contrôleurs
//! (accès sans surveillance) sur un serveur réel.
//!
//! ```text
//! cargo run -p synkeus-core --example multi -- <adresse du serveur>
//! ```
//!
//! L'hôte partage l'écran de `DISPLAY` : lancez-le dans un écran virtuel
//! (Xvfb). Le premier contrôleur décode le H.264, le second non : l'hôte
//! envoie alors du JPEG à tous les deux.

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use synkeus_core::{Core, Event};
use synkeus_proto::{BIN_FRAME_H264, BIN_FRAME_JPEG, PeerMsg, Role};

type Rx = mpsc::Receiver<(&'static str, Event)>;

fn wait(rx: &Rx, what: &str, mut pred: impl FnMut(&'static str, &Event) -> bool) -> Event {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok((who, e)) => {
                if !matches!(e, Event::Cursor { .. }) {
                    println!("  [{who}] {e:?}");
                }
                if pred(who, &e) {
                    return e;
                }
            }
            Err(_) => panic!("délai dépassé en attendant : {what}"),
        }
    }
}

/// Fenêtres des contrôleurs sur l'écran de l'hôte (pour chacun, sa flèche et
/// son nom) : celles, visibles, que le gestionnaire de fenêtres ignore. Sur un
/// écran virtuel, il n'y en a pas d'autres.
#[cfg(target_os = "linux")]
fn arrows() -> anyhow::Result<usize> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, MapState};
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let mut shown = 0;
    for window in conn.query_tree(root)?.reply()?.children {
        // Une fenêtre peut disparaître entre-temps.
        if let Ok(a) = conn.get_window_attributes(window)?.reply() {
            shown += usize::from(a.override_redirect && a.map_state == MapState::VIEWABLE);
        }
    }
    Ok(shown)
}

/// Fait bouger le pointeur de `who` : sa flèche doit apparaître, ou non.
#[cfg(target_os = "linux")]
fn expect_arrow(who: &Core, expected: bool, what: &str) -> anyhow::Result<()> {
    who.send_input(PeerMsg::MouseMove { x: 0.4, y: 0.4 });
    std::thread::sleep(Duration::from_millis(700));
    let windows = arrows()?;
    assert_eq!(windows > 0, expected, "{what} : {windows} fenêtre(s) à l'écran");
    println!("→ {what} ({windows} fenêtre(s))");
    Ok(())
}

/// Attend deux événements, dans n'importe quel ordre.
fn wait_both(
    rx: &Rx,
    what: &str,
    mut first: impl FnMut(&'static str, &Event) -> bool,
    mut second: impl FnMut(&'static str, &Event) -> bool,
) {
    let (mut one, mut two) = (false, false);
    wait(rx, what, |who, e| {
        one |= first(who, e);
        two |= second(who, e);
        one && two
    });
}

/// Images reçues : (JPEG, H.264).
type Frames = Arc<Mutex<(usize, usize)>>;

fn frames_of(frames: &Frames) -> (usize, usize) {
    *frames.lock().unwrap()
}

fn wait_frames(frames: &Frames, what: &str, pred: impl Fn((usize, usize)) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !pred(frames_of(frames)) {
        assert!(Instant::now() < deadline, "délai dépassé en attendant : {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter("warn").init();
    let server = std::env::args().nth(1).expect("adresse du serveur");
    let base = std::env::temp_dir().join(format!("synkeus-multi-{}", std::process::id()));
    let (tx, rx) = mpsc::channel();

    let start = |who: &'static str, dir: &str, frames: Option<Frames>| {
        let t = tx.clone();
        Core::start(
            base.join(dir),
            move |e| drop(t.send((who, e))),
            move |f| {
                if let Some(frames) = &frames {
                    let mut n = frames.lock().unwrap();
                    match f.first() {
                        Some(&BIN_FRAME_JPEG) => n.0 += 1,
                        Some(&BIN_FRAME_H264) => n.1 += 1,
                        _ => {}
                    }
                }
            },
        )
    };
    let (frames_a, frames_b) = (Frames::default(), Frames::default());
    let host = start("hôte", "hote", None)?;
    let a = start("A", "a", Some(frames_a.clone()))?;
    let b = start("B", "b", Some(frames_b.clone()))?;
    a.set_video_decoders(vec!["h264".into()]);

    let cores = [("hôte", &host), ("A", &a), ("B", &b)];
    for (who, core) in cores {
        let dir = base.join(format!("{who}-recus")).to_string_lossy().into_owned();
        core.update_config(|c| {
            c.server_address = server.clone();
            c.download_dir = dir;
        })?;
        core.set_device_name(&format!("Poste {who}"))?;
        core.connect_server();
    }
    // Certificat auto-signé : chacun l'approuve.
    let mut registered = 0;
    while registered < 3 {
        match wait(&rx, "inscription", |_, e| {
            matches!(e, Event::Registered { .. } | Event::CertificateUntrusted { .. })
        }) {
            Event::CertificateUntrusted { fingerprint, .. } => {
                for (_, core) in cores {
                    if core.snapshot().my_id.is_none() && core.config().trusted_certificates.is_empty() {
                        core.trust_certificate(&fingerprint)?;
                    }
                }
            }
            _ => registered += 1,
        }
    }
    let id = |c: &Core| c.snapshot().my_id.unwrap();
    let (host_id, a_id, b_id) = (id(&host), id(&a), id(&b));
    host.set_unattended(true, Some("motdepasse-test"))?;

    // Premier contrôleur.
    a.request_session(&host_id, Some("motdepasse-test".into()));
    wait(&rx, "session de A", |who, e| {
        who == "A" && matches!(e, Event::SessionStarted { role: Role::Viewer, .. })
    });
    wait_frames(&frames_a, "images H.264 pour A, seul", |(_, h)| h >= 2);
    println!("→ A seul reçoit du H.264");

    // Deuxième contrôleur, pendant la session.
    b.request_session(&host_id, Some("motdepasse-test".into()));
    wait_both(
        &rx,
        "session de B, deux contrôleurs chez l'hôte",
        |who, e| who == "B" && matches!(e, Event::SessionStarted { role: Role::Viewer, .. }),
        |who, e| who == "hôte" && matches!(e, Event::Controllers { list, .. } if list.len() == 2),
    );
    let session = host.snapshot().session.unwrap();
    assert_eq!(session.controllers.len(), 2);
    assert_ne!(
        session.controllers[0].color, session.controllers[1].color,
        "couleurs distinctes"
    );
    assert_ne!(
        session.controllers[0].sas, session.controllers[1].sas,
        "clés distinctes"
    );
    assert_eq!(b.snapshot().session.unwrap().sas, session.controllers[1].sas);
    println!(
        "→ deux contrôleurs : {} {} et {} {}",
        session.controllers[0].name,
        session.controllers[0].color,
        session.controllers[1].name,
        session.controllers[1].color
    );
    // B ne décode pas le H.264 : tout le monde passe au JPEG.
    let (ja, jb) = (frames_of(&frames_a).0, frames_of(&frames_b).0);
    wait_frames(&frames_b, "images JPEG pour B", |(j, _)| j > jb + 1);
    wait_frames(&frames_a, "images JPEG pour A", |(j, _)| j > ja + 1);
    assert_eq!(frames_of(&frames_b).1, 0, "B ne reçoit pas de H.264");
    println!("→ les deux reçoivent l'écran (JPEG)");

    // A bouge : B voit son pointeur.
    a.send_input(PeerMsg::MouseMove { x: 0.25, y: 0.75 });
    wait(&rx, "pointeur de A chez B", |who, e| {
        who == "B"
            && matches!(e, Event::Controllers { you, list }
                if *you == b_id && list.iter().any(|c| c.id == a_id && c.pointer == Some((0.25, 0.75))))
    });
    println!("→ B voit le pointeur de A");
    #[cfg(target_os = "linux")]
    expect_arrow(&a, true, "flèche de A montrée par défaut")?;

    // Discussion : de A vers l'hôte et B, avec son nom.
    a.send_chat("Bonjour à tous");
    wait_both(
        &rx,
        "message de A chez l'hôte et chez B",
        |who, e| {
            who == "hôte"
                && matches!(e, Event::ChatMessage { from_me: false, text, from } if text == "Bonjour à tous" && from == "Poste A")
        },
        |who, e| who == "B" && matches!(e, Event::ChatMessage { from_me: false, from, .. } if from == "Poste A"),
    );
    println!("→ discussion à trois");

    // Fichiers : de l'hôte vers les deux, de B vers l'hôte.
    std::fs::create_dir_all(&base)?;
    let for_all = base.join("pour tous.txt");
    std::fs::write(&for_all, "à tous\n")?;
    let from_b = base.join("de B.bin");
    let data: Vec<u8> = (0..3 * 1024 * 1024u32).map(|i| (i >> 5) as u8).collect();
    std::fs::write(&from_b, &data)?;
    host.send_file(for_all);
    b.send_file(from_b);
    let mut got = Vec::new();
    while got.len() < 3 {
        if let Event::TransferDone {
            incoming: true, path, ..
        } = wait(&rx, "fichiers reçus", |_, e| {
            matches!(
                e,
                Event::TransferDone { incoming: true, .. } | Event::TransferFailed { .. }
            )
        }) {
            got.push(path);
        } else {
            panic!("transfert échoué");
        }
    }
    for path in &got {
        let expected: &[u8] = if path.ends_with(".bin") {
            &data
        } else {
            "à tous\n".as_bytes()
        };
        assert_eq!(std::fs::read(path)?, expected, "contenu différent : {path}");
    }
    println!("→ fichiers reçus : {got:?}");

    // L'hôte déconnecte A seul : B garde la main.
    host.end_controller(&a_id);
    wait_both(
        &rx,
        "fin de session de A, un contrôleur chez l'hôte",
        |who, e| who == "A" && matches!(e, Event::SessionEnded { .. }),
        |who, e| who == "hôte" && matches!(e, Event::Controllers { list, .. } if list.len() == 1),
    );
    assert!(host.snapshot().session.is_some(), "la session de l'hôte continue");
    let jb = frames_of(&frames_b).0;
    wait_frames(&frames_b, "B reçoit toujours l'écran", |(j, _)| j > jb + 1);
    println!("→ A déconnecté par l'hôte, B continue");

    // Flèches cachées : pour les contrôleurs qui entrent ensuite.
    host.update_config(|c| c.hide_cursors = Some(true))?;

    // A revient (il retrouve une couleur libre), puis B part.
    std::thread::sleep(Duration::from_millis(2100));
    a.request_session(&host_id, Some("motdepasse-test".into()));
    wait(&rx, "retour de A", |who, e| {
        who == "A" && matches!(e, Event::SessionStarted { role: Role::Viewer, .. })
    });
    #[cfg(target_os = "linux")]
    expect_arrow(&a, false, "A est revenu, sa flèche reste cachée")?;
    // Un Controllers à un seul (A) peut aussi précéder l'annonce vidéo de A :
    // on attend le départ de B lui-même.
    b.end_session();
    wait(&rx, "hôte : B parti", |who, e| {
        who == "hôte" && matches!(e, Event::Notice { message } if message.contains("Poste B"))
    });
    assert_eq!(host.snapshot().session.unwrap().controllers.len(), 1);
    let h = frames_of(&frames_a).1;
    wait_frames(&frames_a, "A seul : de nouveau du H.264", |(_, n)| n > h + 1);
    println!("→ B parti : A seul, de nouveau en H.264");

    host.end_session();
    wait_both(
        &rx,
        "fin de session de A et de l'hôte",
        |who, e| who == "A" && matches!(e, Event::SessionEnded { .. }),
        |who, e| who == "hôte" && matches!(e, Event::SessionEnded { .. }),
    );
    println!("RÉUSSI (plusieurs contrôleurs)");
    std::fs::remove_dir_all(base).ok();
    Ok(())
}
