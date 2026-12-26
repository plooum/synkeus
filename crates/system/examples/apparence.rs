//! Curseur du système et flèches des contrôleurs, sur le bureau courant :
//! `cargo run -p synkeus-system --example apparence`. Sous macOS, tous deux
//! dépendent du fil principal : s'il ne répond pas, l'essai montre ce qu'il fait.

use std::time::Duration;

fn run() -> i32 {
    let mut failures = 0;
    let mut check = |what: &str, ok: bool, detail: String| {
        println!("{} {what} : {detail}", if ok { "OK    " } else { "ÉCHEC " });
        failures += i32::from(!ok);
    };
    println!("autorisations : {:?}", synkeus_system::permissions(false));
    println!("session affichée : {}", synkeus_system::session_on_console());

    let mut watcher = synkeus_system::cursor::Watcher::new().expect("curseur pris en charge");
    let mut marker = synkeus_system::marker::Marker::new((0x3b, 0x82, 0xf6), "Essai").expect("flèche");
    let mut state = None;
    for i in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        state = watcher.poll();
        marker.show_at(200 + i * 10, 200 + i * 5);
        marker.tick();
    }
    let shape = state
        .as_ref()
        .and_then(|s| s.shape.as_ref())
        .map(|s| (s.width, s.height));
    check(
        "curseur",
        shape.is_some(),
        format!("{:?}, forme {shape:?}", state.map(|s| (s.x, s.y, s.visible))),
    );
    #[cfg(target_os = "macos")]
    let windows = synkeus_system::macos::own_windows();
    #[cfg(target_os = "macos")]
    check("flèche", !windows.is_empty(), format!("fenêtres {windows:?}"));
    #[cfg(target_os = "macos")]
    if failures > 0 {
        let _ = std::process::Command::new("/usr/bin/sample")
            .args([&std::process::id().to_string(), "1", "-mayDie"])
            .status();
        std::thread::sleep(Duration::from_secs(1));
    }
    failures.min(1)
}

fn main() {
    synkeus_system::init_process();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(std::io::stderr)
        .init();
    std::process::exit(synkeus_system::run_headless(run));
}
