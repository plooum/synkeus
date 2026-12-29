//! Presse-papier partagé (texte) pendant une session.
//!
//! Un fil d'exécution dédié surveille le presse-papier local et envoie
//! chaque nouveau contenu au pair ; il applique aussi le contenu reçu. Le
//! contenu présent au début de la session n'est jamais envoyé : seule une
//! copie faite pendant la session est partagée.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use synkeus_proto::{MAX_CLIPBOARD_LEN, PeerMsg};
use tokio::sync::mpsc;

#[cfg(not(target_os = "android"))]
use arboard::Clipboard;

/// Presse-papier d'Android, lisible seulement quand SynKeus est au premier plan.
#[cfg(target_os = "android")]
struct Clipboard;

#[cfg(target_os = "android")]
impl Clipboard {
    fn new() -> Result<Self, String> {
        Ok(Self)
    }

    fn get_text(&mut self) -> Result<String, ()> {
        synkeus_system::android::clipboard().ok_or(())
    }

    fn set_text(&mut self, text: String) -> Result<(), String> {
        synkeus_system::android::set_clipboard(&text)
    }
}

const POLL: Duration = Duration::from_millis(500);

pub struct ClipboardSync {
    stop: Arc<AtomicBool>,
    set_tx: std::sync::mpsc::Sender<String>,
}

impl ClipboardSync {
    /// `enabled` reflète le réglage « presse-papier partagé », modifiable en cours de session.
    pub fn start(enabled: Arc<AtomicBool>, out: mpsc::UnboundedSender<PeerMsg>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (set_tx, set_rx) = std::sync::mpsc::channel::<String>();
        let thread_stop = stop.clone();
        std::thread::Builder::new()
            .name("synkeus-clipboard".into())
            .spawn(move || run(thread_stop, enabled, set_rx, out))
            .expect("création du fil du presse-papier");
        Self { stop, set_tx }
    }

    /// File où déposer le texte reçu du pair, pour qu'il soit appliqué.
    pub fn sender(&self) -> std::sync::mpsc::Sender<String> {
        self.set_tx.clone()
    }
}

impl Drop for ClipboardSync {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn run(
    stop: Arc<AtomicBool>,
    enabled: Arc<AtomicBool>,
    set_rx: std::sync::mpsc::Receiver<String>,
    out: mpsc::UnboundedSender<PeerMsg>,
) {
    // L'objet doit vivre toute la session : sous X11, c'est lui qui fournit
    // le contenu copié aux autres applications.
    let mut clipboard = match Clipboard::new() {
        Ok(c) => c,
        Err(e) => return tracing::warn!("presse-papier indisponible : {e}"),
    };
    let mut last = clipboard.get_text().ok();
    loop {
        match set_rx.recv_timeout(POLL) {
            Ok(text) => {
                if enabled.load(Ordering::Relaxed) && clipboard.set_text(text.clone()).is_ok() {
                    last = Some(text);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let current = clipboard.get_text().ok();
        if current.is_none() || current == last {
            continue;
        }
        last = current;
        // Désactivé : on suit le contenu sans l'envoyer, pour ne pas envoyer
        // une ancienne copie quand le partage est réactivé.
        if let Some(text) = &last
            && enabled.load(Ordering::Relaxed)
            && !text.is_empty()
            && text.len() <= MAX_CLIPBOARD_LEN
        {
            let _ = out.send(PeerMsg::Clipboard { text: text.clone() });
        }
    }
}
