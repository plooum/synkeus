//! Aiguillage des requêtes HTTP reçues sur le port du serveur :
//!
//! * WebSocket sur `/api/live` : état du serveur en direct, pour le tableau
//!   de bord (connexion admin exigée) ;
//! * WebSocket sur `/api/client` : client web (connexion admin exigée, qui
//!   tient lieu de mot de passe du serveur) ;
//! * tout autre WebSocket : protocole Synkeus des clients ([`crate::conn`]) ;
//! * `/maj/…` : mises à jour des applications ([`crate::maj`]) ;
//! * `/telecharger` : page de téléchargement des applications, dont la liste
//!   demande un mot de passe de client (ou une connexion admin) ;
//! * sinon : pages du tableau de bord (intégrées au binaire), API de
//!   connexion et gestion des mots de passe des clients (admin exigé).
//!
//! Seul le mot de passe d'administration ouvre le tableau de bord : ceux des
//! clients ne servent qu'à connecter un appareil.
//!
//! Une seule requête par connexion HTTP (pas de keep-alive) : le tableau de
//! bord n'en fait que quelques-unes.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use rand::Rng;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

use crate::access::ClientPasswords;
use crate::config::Config;
use crate::hub::Hub;

pub const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 4 * 1024;
/// Durée d'une connexion au tableau de bord.
const ADMIN_SESSION: Duration = Duration::from_secs(12 * 3600);
const COOKIE: &str = "synkeus_admin";
/// Intervalle de vérification de l'état, pour le direct.
const LIVE_TICK: Duration = Duration::from_millis(500);

/// Fichiers du tableau de bord : chemin, type, contenu.
const FILES: &[(&str, &str, &[u8])] = &[
    ("/", "text/html; charset=utf-8", include_bytes!("../web/index.html")),
    (
        "/tableau.css",
        "text/css; charset=utf-8",
        include_bytes!("../web/tableau.css"),
    ),
    (
        "/tableau.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/tableau.js"),
    ),
    ("/logo.png", "image/png", include_bytes!("../../client/ui/logo.png")),
    (
        "/controle.html",
        "text/html; charset=utf-8",
        include_bytes!("../web/controle.html"),
    ),
    (
        "/controle.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/controle.js"),
    ),
    (
        "/h264.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../../client/ui/h264.js"),
    ),
    (
        "/zoom.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../../client/ui/zoom.js"),
    ),
    (
        "/pointeurs.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../../client/ui/pointeurs.js"),
    ),
    (
        "/clavier.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../../client/ui/clavier.js"),
    ),
    (
        "/telecharger",
        "text/html; charset=utf-8",
        include_bytes!("../web/telecharger.html"),
    ),
    (
        "/telecharger.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/telecharger.js"),
    ),
    // Construits par crates/web/construire.sh.
    (
        "/wasm/synkeus_web.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/wasm/synkeus_web.js"),
    ),
    (
        "/wasm/synkeus_web_bg.wasm",
        "application/wasm",
        include_bytes!("../web/wasm/synkeus_web_bg.wasm"),
    ),
];

/// Connexions au tableau de bord en cours : jeton → expiration.
#[derive(Default)]
pub struct Admin {
    sessions: Mutex<HashMap<String, Instant>>,
}

impl Admin {
    fn open(&self) -> String {
        let token = hex::encode(rand::rng().random::<[u8; 32]>());
        let mut s = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        s.retain(|_, exp| *exp > now);
        s.insert(token.clone(), now + ADMIN_SESSION);
        token
    }

    fn valid(&self, token: Option<&str>) -> bool {
        let Some(token) = token else { return false };
        let s = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        s.get(token).is_some_and(|exp| *exp > Instant::now())
    }

    fn close(&self, token: Option<&str>) {
        if let Some(token) = token {
            self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(token);
        }
    }
}

pub struct Request {
    pub method: String,
    pub path: String,
    headers: Vec<(String, String)>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn is_websocket(&self) -> bool {
        self.header("upgrade")
            .is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
    }

    /// Requête venue d'une page de ce serveur (ou d'un programme, sans
    /// `Origin`) : protège les WebSocket authentifiés par cookie des pages
    /// d'autres sites, même voisins (sous-domaines).
    pub fn same_origin(&self) -> bool {
        let Some(origin) = self.header("origin") else {
            return true;
        };
        let host = origin.split_once("://").map_or(origin, |(_, h)| h);
        self.header("host").is_some_and(|h| h.eq_ignore_ascii_case(host))
    }

    /// Transmise par un proxy inverse HTTPS.
    pub fn proxied(&self) -> bool {
        match self.header("x-forwarded-proto") {
            Some(proto) => proto.eq_ignore_ascii_case("https"),
            None => ["x-forwarded-for", "x-real-ip", "forwarded", "via"]
                .iter()
                .any(|h| self.header(h).is_some()),
        }
    }

    fn cookie(&self, name: &str) -> Option<&str> {
        self.header("cookie")?.split(';').find_map(|kv| {
            let (k, v) = kv.trim().split_once('=')?;
            (k == name).then_some(v)
        })
    }
}

/// Lit l'en-tête de la requête (et ce qui a pu le suivre).
pub async fn read_head<S: AsyncRead + Unpin>(stream: &mut S) -> Option<(Request, Vec<u8>)> {
    let mut buf = Vec::with_capacity(1024);
    let end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > MAX_HEAD {
            return None;
        }
        let mut chunk = [0u8; 2048];
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = std::str::from_utf8(&buf[..end]).ok()?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?.to_string(), first.next()?);
    let path = target.split('?').next().unwrap_or("/").to_string();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    Some((Request { method, path, headers }, buf))
}

/// Renvoie vers la même page en HTTPS.
pub fn to_https(req: &Request) -> Vec<u8> {
    let valid = |h: &&str| h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b));
    match req.header("host").filter(valid) {
        Some(host) if req.path.starts_with('/') => {
            let to = format!("https://{host}{}", req.path);
            response(307, "text/plain; charset=utf-8", b"", &[("Location", &to)])
        }
        _ => response(400, "text/plain; charset=utf-8", "HTTPS requis".as_bytes(), &[]),
    }
}

/// Connexion HTTP simple reçue sur le port HTTPS.
pub async fn redirect<S: AsyncRead + AsyncWrite + Unpin>(mut stream: S) {
    if let Ok(Some((req, _))) = timeout(HEAD_TIMEOUT, read_head(&mut stream)).await {
        let _ = stream.write_all(&to_https(&req)).await;
        let _ = stream.shutdown().await;
    }
}

/// Position du corps de la requête dans les octets déjà lus.
pub fn body_start(buf: &[u8]) -> usize {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(buf.len(), |p| p + 4)
}

/// Ce que partagent toutes les connexions.
pub struct Shared {
    pub hub: Arc<Hub>,
    pub cfg: Arc<Config>,
    pub admin: Admin,
    pub passwords: Arc<ClientPasswords>,
    pub updates: crate::maj::Updates,
}

pub async fn serve<S>(mut stream: S, addr: String, shared: Arc<Shared>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Ok(Some((req, buf))) = timeout(HEAD_TIMEOUT, read_head(&mut stream)).await else {
        return tracing::debug!("{addr} : requête HTTP illisible");
    };
    let replay = Replay {
        prefix: buf,
        pos: 0,
        inner: stream,
    };
    let hub = shared.hub.clone();
    let passwords = shared.passwords.clone();
    if req.is_websocket() {
        let authed = shared.cfg.admin_password.is_some() && req.same_origin() && shared.admin.valid(req.cookie(COOKIE));
        match req.path.as_str() {
            "/api/live" => live(replay, authed, req.cookie(COOKIE).map(String::from), shared).await,
            "/api/client" if authed => crate::conn::serve(replay, addr, hub, passwords, true).await,
            _ => crate::conn::serve(replay, addr, hub, passwords, false).await,
        }
        return;
    }
    let mut stream = replay;
    if let ("GET", Some(name)) = (req.method.as_str(), req.path.strip_prefix(crate::maj::PATH)) {
        shared.updates.send(&mut stream.inner, name, &addr).await;
        let _ = stream.inner.shutdown().await;
        return;
    }
    let response = route(&mut stream, &req, &addr, &shared).await;
    let _ = stream.inner.write_all(&response).await;
    let _ = stream.inner.shutdown().await;
}

async fn route<S: AsyncRead + Unpin>(stream: &mut Replay<S>, req: &Request, addr: &str, shared: &Shared) -> Vec<u8> {
    let Shared {
        hub,
        cfg,
        admin,
        passwords,
        updates,
    } = shared;
    let authed = admin.valid(req.cookie(COOKIE));
    match (req.method.as_str(), req.path.as_str()) {
        ("GET" | "HEAD", path) => {
            if path == "/api/etat" {
                if !authed {
                    return json(401, r#"{"erreur":"connexion requise"}"#, &[]);
                }
                let body = serde_json::to_string(&hub.overview()).expect("sérialisable");
                return json(200, &body, &[]);
            }
            if path == "/api/acces" {
                if !authed {
                    return json(401, r#"{"erreur":"connexion requise"}"#, &[]);
                }
                return json(200, &access_list(passwords).to_string(), &[]);
            }
            if path == "/api/session" {
                let body = serde_json::json!({
                    "connecte": authed,
                    "active": cfg.admin_password.is_some(),
                    "version": env!("CARGO_PKG_VERSION"),
                });
                return json(200, &body.to_string(), &[]);
            }
            if path == "/api/telechargements" {
                if !authed && !passwords.is_open() {
                    return json(401, r#"{"erreur":"mot de passe requis"}"#, &[]);
                }
                return json(200, &downloads(updates).to_string(), &[]);
            }
            match FILES.iter().find(|(p, _, _)| *p == path) {
                Some((_, mime, data)) => framed_response(200, mime, data, &[], &cfg.frame_ancestors),
                None => response(404, "text/plain; charset=utf-8", "Page introuvable".as_bytes(), &[]),
            }
        }
        ("POST", "/api/connexion") => {
            let Some(expected) = &cfg.admin_password else {
                return json(403, r#"{"erreur":"tableau de bord désactivé"}"#, &[]);
            };
            let Some(body) = body(stream, req).await else {
                return json(400, r#"{"erreur":"requête invalide"}"#, &[]);
            };
            let given = serde_json::from_slice::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v.get("mot_de_passe").and_then(|p| p.as_str()).map(String::from))
                .unwrap_or_default();
            let (admin_hash, client_hash) = (expected.clone(), cfg.password.clone());
            let (ok, shared_with_clients) = crate::secret::run(move || {
                let ok = admin_hash.verify(&given);
                (ok, ok && client_hash.is_some_and(|c| c.verify(&given)))
            })
            .await;
            if shared_with_clients {
                // Deux empreintes ne se comparent pas au démarrage : vérifié ici.
                tracing::error!("admin_password est identique à password : tableau de bord refusé");
                return json(
                    403,
                    r#"{"erreur":"admin_password doit être différent de password"}"#,
                    &[],
                );
            }
            if !ok {
                tracing::warn!("{addr} : mot de passe du tableau de bord incorrect");
                // Ralentit les essais en série.
                tokio::time::sleep(Duration::from_secs(1)).await;
                return json(401, r#"{"erreur":"mot de passe incorrect"}"#, &[]);
            }
            tracing::info!("{addr} : connexion au tableau de bord");
            let cookie = format!(
                "{COOKIE}={}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={}",
                admin.open(),
                ADMIN_SESSION.as_secs()
            );
            json(200, "{}", &[("Set-Cookie", &cookie)])
        }
        ("POST", "/api/telechargements") => {
            let Some(body) = body(stream, req).await else {
                return json(400, r#"{"erreur":"requête invalide"}"#, &[]);
            };
            let body = serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default();
            let given = body
                .get("mot_de_passe")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let passwords = passwords.clone();
            if crate::secret::run(move || passwords.check(&given)).await.is_none() {
                tracing::warn!("{addr} : mot de passe de la page de téléchargement incorrect");
                // Ralentit les essais en série.
                tokio::time::sleep(Duration::from_secs(1)).await;
                return json(401, r#"{"erreur":"mot de passe incorrect"}"#, &[]);
            }
            json(200, &downloads(updates).to_string(), &[])
        }
        ("POST", "/api/acces" | "/api/acces/supprimer" | "/api/acces/retablir") => {
            // Le cookie est en SameSite=Strict ; l'origine est vérifiée en plus.
            if !authed || !req.same_origin() {
                return json(401, r#"{"erreur":"connexion requise"}"#, &[]);
            }
            let Some(body) = body(stream, req).await else {
                return json(400, r#"{"erreur":"requête invalide"}"#, &[]);
            };
            let body = serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default();
            let field = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            if req.path == "/api/acces" {
                let password = field("mot_de_passe");
                let (pw, name) = (passwords.clone(), field("nom"));
                match crate::secret::run(move || pw.create(&name, Some(password.as_str()))).await {
                    Ok((view, clear)) => {
                        passwords.journal("création", &view.id, &view.nom, addr);
                        tracing::info!("{addr} : mot de passe client « {} » créé", view.nom);
                        let out = serde_json::json!({ "acces": view, "mot_de_passe": clear });
                        json(200, &out.to_string(), &[])
                    }
                    Err(e) => json(400, &serde_json::json!({ "erreur": e }).to_string(), &[]),
                }
            } else if req.path == "/api/acces/retablir" {
                match passwords.restore(&field("id")) {
                    Ok(view) => {
                        passwords.journal("rétablissement", &view.id, &view.nom, addr);
                        tracing::info!("{addr} : mot de passe client « {} » rétabli", view.nom);
                        json(200, &serde_json::json!({ "acces": view }).to_string(), &[])
                    }
                    Err(e) => json(400, &serde_json::json!({ "erreur": e }).to_string(), &[]),
                }
            } else {
                let id = field("id");
                let Some(name) = passwords.remove(&id) else {
                    return json(404, r#"{"erreur":"mot de passe introuvable"}"#, &[]);
                };
                passwords.journal("suppression", &id, &name, addr);
                let n = hub.disconnect_access(&id);
                tracing::info!("{addr} : mot de passe client « {name} » supprimé, {n} appareil(s) déconnecté(s)");
                json(200, &serde_json::json!({ "deconnectes": n }).to_string(), &[])
            }
        }
        ("POST", "/api/deconnexion") => {
            admin.close(req.cookie(COOKIE));
            let cookie = format!("{COOKIE}=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0");
            json(200, "{}", &[("Set-Cookie", &cookie)])
        }
        _ => response(
            405,
            "text/plain; charset=utf-8",
            "Méthode non autorisée".as_bytes(),
            &[],
        ),
    }
}

async fn body<S: AsyncRead + Unpin>(stream: &mut Replay<S>, req: &Request) -> Option<Vec<u8>> {
    let start = body_start(&stream.prefix);
    read_body(&mut stream.inner, &stream.prefix[start..], req, MAX_BODY).await
}

/// Lit le corps de la requête, dont `first` est déjà reçu.
pub async fn read_body<S: AsyncRead + Unpin>(
    stream: &mut S,
    first: &[u8],
    req: &Request,
    max: usize,
) -> Option<Vec<u8>> {
    let len: usize = req.header("content-length")?.parse().ok()?;
    if len > max {
        return None;
    }
    let mut body = first.to_vec();
    while body.len() < len {
        let mut chunk = [0u8; 1024];
        let n = timeout(HEAD_TIMEOUT, stream.read(&mut chunk)).await.ok()?.ok()?;
        if n == 0 {
            return None;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    Some(body)
}

/// Applications proposées, pour la page de téléchargement. Le mot de passe ne
/// protège que cette liste : les paquets, publics, se téléchargent aussi sans
/// lui à l'adresse exacte que donne le catalogue des mises à jour.
fn downloads(updates: &crate::maj::Updates) -> serde_json::Value {
    let Some((catalog, dir)) = updates.current() else {
        return serde_json::json!({ "version": null, "fichiers": [] });
    };
    let files: Vec<_> = catalog
        .files
        .iter()
        .filter(|(_, p)| dir.join(&p.name).is_file())
        .map(|(key, p)| serde_json::json!({ "cle": key, "nom": p.name, "taille": p.size }))
        .collect();
    serde_json::json!({ "version": catalog.version, "fichiers": files })
}

/// Mots de passe des clients, pour le tableau de bord.
fn access_list(passwords: &ClientPasswords) -> serde_json::Value {
    serde_json::json!({
        "ouvert": passwords.is_open(),
        "fichier": passwords.has_config_password(),
        "mots_de_passe": passwords.list(),
        "supprimes": passwords.deleted(),
    })
}

/// État du serveur poussé au tableau de bord à chaque changement.
async fn live<S>(stream: Replay<S>, allowed: bool, token: Option<String>, shared: Arc<Shared>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let Ok(ws) = tokio_tungstenite::accept_async(stream).await else {
        return;
    };
    let (mut sink, mut incoming) = ws.split();
    if !allowed {
        let _ = sink.send(Message::text(r#"{"erreur":"connexion requise"}"#)).await;
        let _ = sink.close().await;
        return;
    }
    let mut last = String::new();
    let mut tick = tokio::time::interval(LIVE_TICK);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if !shared.admin.valid(token.as_deref()) {
                    let _ = sink.send(Message::text(r#"{"erreur":"connexion expirée"}"#)).await;
                    break;
                }
                let now = serde_json::to_string(&shared.hub.overview()).expect("sérialisable");
                if now != last {
                    if sink.send(Message::text(now.clone())).await.is_err() {
                        break;
                    }
                    last = now;
                }
            }
            msg = incoming.next() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
    let _ = sink.close().await;
}

pub fn json(status: u16, body: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    response(status, "application/json", body.as_bytes(), extra)
}

pub fn response(status: u16, mime: &str, body: &[u8], extra: &[(&str, &str)]) -> Vec<u8> {
    framed_response(status, mime, body, extra, "'none'")
}

/// Réponse que les sites de `ancestors` peuvent afficher dans un cadre.
fn framed_response(status: u16, mime: &str, body: &[u8], extra: &[(&str, &str)], ancestors: &str) -> Vec<u8> {
    let reason = match status {
        200 => "OK",
        307 => "Temporary Redirect",
        503 => "Service Unavailable",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Method Not Allowed",
    };
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; img-src 'self' data: blob:; frame-ancestors {ancestors}; base-uri 'none'; form-action 'self'\r\n",
        body.len()
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

/// Flux qui rend d'abord les octets déjà lus (l'en-tête HTTP), puis la suite.
struct Replay<S> {
    prefix: Vec<u8>,
    pos: usize,
    inner: S,
}

impl<S: AsyncRead + Unpin> AsyncRead for Replay<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        if self.pos < self.prefix.len() {
            let n = buf.remaining().min(self.prefix.len() - self.pos);
            let start = self.pos;
            buf.put_slice(&self.prefix[start..start + n]);
            self.pos += n;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Replay<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, data)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn head_and_replay() {
        let raw = b"POST /api/connexion?x=1 HTTP/1.1\r\nHost: a\r\nCookie: a=1; synkeus_admin=abc\r\nContent-Length: 2\r\n\r\n{}";
        let mut input = &raw[..];
        let (req, buf) = read_head(&mut input).await.unwrap();
        assert_eq!((req.method.as_str(), req.path.as_str()), ("POST", "/api/connexion"));
        assert_eq!(req.cookie(COOKIE), Some("abc"));
        assert!(!req.is_websocket());
        let mut replay = Replay {
            prefix: buf,
            pos: 0,
            inner: &b""[..],
        };
        assert_eq!(body(&mut replay, &req).await.unwrap(), b"{}");
        let mut all = Vec::new();
        replay.read_to_end(&mut all).await.unwrap();
        assert_eq!(all, raw);
    }

    async fn parse(extra: &str) -> Request {
        let raw = format!("GET /api/client HTTP/1.1\r\nHost: relais.exemple:8443\r\nUpgrade: websocket\r\n{extra}\r\n");
        read_head(&mut raw.as_bytes()).await.unwrap().0
    }

    #[tokio::test]
    async fn origin() {
        assert!(parse("").await.same_origin(), "programme sans Origin");
        assert!(parse("Origin: https://relais.exemple:8443\r\n").await.same_origin());
        assert!(!parse("Origin: https://ha.relais.exemple\r\n").await.same_origin());
        assert!(!parse("Origin: https://relais.exemple\r\n").await.same_origin());
    }

    #[test]
    fn admin_tokens() {
        let admin = Admin::default();
        let t = admin.open();
        assert!(admin.valid(Some(&t)));
        assert!(!admin.valid(Some("autre")));
        assert!(!admin.valid(None));
        admin.close(Some(&t));
        assert!(!admin.valid(Some(&t)));
    }
}
