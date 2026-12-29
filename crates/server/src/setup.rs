//! Première configuration, depuis un navigateur : le serveur démarré avec
//! `--setup` et sans fichier de configuration (image Docker) ne sert qu'une
//! page, qui demande l'adresse, le certificat et les mots de passe. Il écrit
//! ensuite sa configuration et démarre normalement.
//!
//! Un code, affiché dans les messages du serveur, prouve que la personne a
//! accès à la machine : sans lui, le premier venu prendrait le serveur.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::time::timeout;

use crate::access;
use crate::config::{Setup as Target, TlsMode};
use crate::http::{self, Request, json as reply};
use crate::secret::Secret;
use crate::tls;

/// Un certificat et sa clé tiennent largement dans la requête.
const MAX_BODY: usize = 128 * 1024;
const FILES: &[(&str, &str, &[u8])] = &[
    (
        "/",
        "text/html; charset=utf-8",
        include_bytes!("../web/installation.html"),
    ),
    (
        "/installation.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/installation.js"),
    ),
    (
        "/tableau.css",
        "text/css; charset=utf-8",
        include_bytes!("../web/tableau.css"),
    ),
    ("/logo.png", "image/png", include_bytes!("../../client/ui/logo.png")),
];

struct Setup {
    target: Target,
    code: String,
    fingerprint: String,
    /// Une seule configuration à la fois, et une seule fois.
    done: tokio::sync::Mutex<bool>,
    finished: Notify,
}

/// Sert la page jusqu'à ce que la configuration soit écrite.
pub async fn run(target: Target) -> Result<()> {
    std::fs::create_dir_all(&target.data_dir)
        .with_context(|| format!("création du dossier {}", target.data_dir.display()))?;
    let names = TlsMode::SelfSigned {
        names: vec!["localhost".into(), "127.0.0.1".into()],
    };
    // Le même certificat servira ensuite, s'il reste auto-signé.
    let tls = tls::load(&names, &target.data_dir)?.context("certificat auto-signé")?;
    let listener = TcpListener::bind(target.listen)
        .await
        .with_context(|| format!("écoute sur {}", target.listen))?;
    let setup = Arc::new(Setup {
        code: new_code(),
        fingerprint: tls.fingerprint,
        target,
        done: tokio::sync::Mutex::new(false),
        finished: Notify::new(),
    });
    announce(&setup);
    loop {
        let (tcp, addr) = tokio::select! {
            res = listener.accept() => match res {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!("accept : {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
            () = setup.finished.notified() => {
                tracing::info!("configuration enregistrée dans {}", setup.target.path.display());
                return Ok(());
            }
            _ = tokio::signal::ctrl_c() => std::process::exit(0),
        };
        let (setup, acceptor) = (setup.clone(), tls.acceptor.clone());
        tokio::spawn(async move {
            if tls::starts_tls(&tcp).await {
                if let Ok(Ok(stream)) = timeout(Duration::from_secs(10), acceptor.accept(tcp)).await {
                    setup.serve(stream, addr.to_string(), false).await;
                }
            } else {
                setup.serve(tcp, addr.to_string(), true).await;
            }
        });
    }
}

/// Lettres et chiffres sans ambiguïté, comme les mots de passe générés.
fn new_code() -> String {
    access::generate().chars().filter(|c| *c != '-').take(8).collect()
}

fn shown(code: &str) -> String {
    format!("{}-{}", &code[..4], &code[4..]).to_uppercase()
}

fn announce(setup: &Setup) {
    let line = "=".repeat(68);
    println!(
        "\n{line}\n  SynKeus : première configuration\n\n  \
         1. Ouvrez dans un navigateur :  https://<adresse de ce serveur>:{}/\n     \
         (l'avertissement sur le certificat est normal la première fois)\n\n  \
         2. Saisissez ce code :          {}\n{line}\n",
        setup.target.listen.port(),
        shown(&setup.code)
    );
}

impl Setup {
    /// `clear` : connexion sans TLS, acceptée seulement d'un proxy HTTPS.
    async fn serve<S>(&self, mut stream: S, addr: String, clear: bool)
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let Ok(Some((req, buf))) = timeout(http::HEAD_TIMEOUT, http::read_head(&mut stream)).await else {
            return;
        };
        let proxied = req.proxied();
        let mut finished = false;
        let response = if clear && !proxied {
            http::to_https(&req)
        } else if req.is_websocket() {
            reply(503, r#"{"erreur":"serveur pas encore configuré"}"#, &[])
        } else if req.method == "POST" {
            let start = http::body_start(&buf);
            match http::read_body(&mut stream, &buf[start..], &req, MAX_BODY).await {
                Some(body) => {
                    let body = serde_json::from_slice(&body).unwrap_or_default();
                    match self.post(&req, &body, &addr, proxied).await {
                        Ok(v) => {
                            finished = req.path == "/api/installation";
                            reply(200, &v.to_string(), &[])
                        }
                        Err((status, e)) => reply(status, &json!({ "erreur": e }).to_string(), &[]),
                    }
                }
                None => reply(400, r#"{"erreur":"requête invalide"}"#, &[]),
            }
        } else {
            match FILES.iter().find(|(p, _, _)| *p == req.path) {
                Some((_, mime, data)) => http::response(200, mime, data, &[]),
                // Tableau de bord, page de téléchargement : pas encore.
                None => http::response(307, "text/plain; charset=utf-8", b"", &[("Location", "/")]),
            }
        };
        let _ = stream.write_all(&response).await;
        let _ = stream.shutdown().await;
        if finished {
            self.finished.notify_one();
        }
    }

    async fn post(&self, req: &Request, body: &Value, addr: &str, proxied: bool) -> Result<Value, (u16, String)> {
        if !req.same_origin() {
            return Err((403, "requête refusée".into()));
        }
        let given: String = field(body, "code")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        if !given.eq_ignore_ascii_case(&self.code) {
            tracing::warn!("{addr} : code de première configuration incorrect");
            // Ralentit les essais en série.
            tokio::time::sleep(Duration::from_secs(1)).await;
            return Err((
                401,
                "code incorrect : il est affiché dans les messages du serveur".into(),
            ));
        }
        match req.path.as_str() {
            "/api/installation/code" => Ok(json!({ "proxy": proxied })),
            "/api/installation" => {
                let mut done = self.done.lock().await;
                if *done {
                    return Err((403, "le serveur est déjà configuré".into()));
                }
                let result = self.save(body).await.map_err(|e| (400, e))?;
                *done = true;
                Ok(result)
            }
            _ => Err((404, "adresse inconnue".into())),
        }
    }

    /// Vérifie les réponses et écrit la configuration. Renvoie ce qu'il faut
    /// noter : adresse, mots de passe générés, empreinte du certificat.
    async fn save(&self, body: &Value) -> Result<Value, String> {
        let address = field(body, "adresse").trim().to_string();
        let host = host_of(&address).ok_or("adresse du serveur invalide")?;
        let (admin, new_admin) = password(body, "admin", "d'administration")?;
        let (client, new_client) = password(body, "client", "des applications")?;
        if admin == client {
            return Err("les deux mots de passe doivent être différents".into());
        }

        let mut doc = toml_edit::DocumentMut::new();
        let (a, c) = (admin.clone(), client.clone());
        let hashes = crate::secret::run(move || Ok::<_, anyhow::Error>((Secret::hash(&a)?, Secret::hash(&c)?))).await;
        let (a, c) = hashes.map_err(|e| e.to_string())?;
        doc["admin_password"] = toml_edit::value(a.to_string());
        doc["password"] = toml_edit::value(c.to_string());
        let mut section = toml_edit::Table::new();
        let mut fingerprint = None;
        match field(body, "certificat") {
            "auto" => {
                let names: toml_edit::Array = [host.as_str(), "localhost", "127.0.0.1"].into_iter().collect();
                section["self_signed_names"] = toml_edit::value(names);
                fingerprint = Some(&self.fingerprint);
            }
            "proxy" => section["enabled"] = toml_edit::value(false),
            "fichiers" => {
                let (cert, key) = self.save_certificate(field(body, "cert"), field(body, "cle"))?;
                section["cert"] = toml_edit::value(cert.to_string_lossy().as_ref());
                section["key"] = toml_edit::value(key.to_string_lossy().as_ref());
            }
            _ => return Err("choisissez un certificat".into()),
        }
        doc["tls"] = toml_edit::Item::Table(section);
        let text = format!(
            "# Écrit par la première configuration. Pour la refaire :\n\
             #   docker exec synkeus /synkeus-server --reset-setup && docker restart synkeus\n{doc}"
        );
        let tmp = self.target.path.with_extension("toml.tmp");
        let write = || -> std::io::Result<()> {
            if let Some(dir) = self.target.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            access::write_private(&tmp, text.as_bytes())?;
            std::fs::rename(&tmp, &self.target.path)
        };
        write().map_err(|e| format!("écriture de {} impossible : {e}", self.target.path.display()))?;
        Ok(json!({
            "adresse": address,
            "admin": new_admin.then_some(admin),
            "client": new_client.then_some(client),
            "empreinte": fingerprint,
        }))
    }

    /// Enregistre le certificat fourni, s'il est utilisable.
    fn save_certificate(&self, cert: &str, key: &str) -> Result<(PathBuf, PathBuf), String> {
        if cert.trim().is_empty() || key.trim().is_empty() {
            return Err("choisissez le certificat et sa clé".into());
        }
        let dir = self.target.data_dir.join("tls");
        let (cert_path, key_path) = (dir.join("fullchain.pem"), dir.join("privkey.pem"));
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(&dir)?;
            access::write_private(&cert_path, cert.as_bytes())?;
            access::write_private(&key_path, key.as_bytes())
        };
        write().map_err(|e| format!("enregistrement du certificat impossible : {e}"))?;
        let mode = TlsMode::Files {
            cert: cert_path.clone(),
            key: key_path.clone(),
        };
        if let Err(e) = tls::load(&mode, &self.target.data_dir) {
            let _ = std::fs::remove_dir_all(&dir);
            tracing::warn!("certificat refusé : {e:#}");
            return Err(
                "certificat ou clé inutilisable : il faut deux fichiers PEM, la chaîne complète et sa clé".into(),
            );
        }
        Ok((cert_path, key_path))
    }
}

fn field<'a>(body: &'a Value, name: &str) -> &'a str {
    body.get(name).and_then(Value::as_str).unwrap_or_default()
}

/// Mot de passe donné, ou généré s'il est vide (et alors `true`).
fn password(body: &Value, name: &str, label: &str) -> Result<(String, bool), String> {
    match field(body, name) {
        "" => Ok((access::generate(), true)),
        p if p.chars().count() < access::MIN_LEN => Err(format!(
            "mot de passe {label} trop court : {} caractères au moins",
            access::MIN_LEN
        )),
        p if p.chars().count() > access::MAX_LEN => Err(format!("mot de passe {label} trop long")),
        p => Ok((p.to_string(), false)),
    }
}

/// Nom ou adresse IP, sans le port : « relais.exemple.org:8443 », « [::1]:8443 ».
fn host_of(address: &str) -> Option<String> {
    let (host, port) = match address.strip_prefix('[') {
        Some(v6) => v6.split_once(']')?,
        None => address.split_at(address.find(':').unwrap_or(address.len())),
    };
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':');
    let port_ok = port.is_empty() || port.strip_prefix(':')?.parse::<u16>().is_ok_and(|p| p > 0);
    (port_ok && !host.is_empty() && host.len() <= 253 && host.chars().all(valid)).then(|| host.to_string())
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::config::{Args, Config};

    fn setup(name: &str) -> Setup {
        let dir = std::env::temp_dir().join(format!("synkeus-installation-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Setup {
            target: Target {
                path: dir.join("synkeus-server.toml"),
                data_dir: dir,
                listen: "127.0.0.1:0".parse().unwrap(),
            },
            code: "abcd2345".into(),
            fingerprint: "AB:CD".into(),
            done: tokio::sync::Mutex::new(false),
            finished: Notify::new(),
        }
    }

    async fn request(s: &Setup, path: &str, extra: &str, body: &Value, clear: bool) -> String {
        let body = body.to_string();
        let raw = format!(
            "POST {path} HTTP/1.1\r\nHost: relais.exemple:8443\r\n{extra}Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        client.write_all(raw.as_bytes()).await.unwrap();
        s.serve(server, "test".into(), clear).await;
        let mut out = String::new();
        tokio::io::AsyncReadExt::read_to_string(&mut client, &mut out)
            .await
            .unwrap();
        out
    }

    #[tokio::test]
    async fn configures_once_with_the_code() {
        let s = setup("code");
        let mut body = json!({ "code": "XXXX-2345", "adresse": "relais.exemple:8443", "certificat": "auto", "admin": "admin-2026" });
        let path = "/api/installation";
        assert!(request(&s, path, "", &body, false).await.starts_with("HTTP/1.1 401 "));
        assert!(!s.target.path.exists(), "rien sans le bon code");
        body["code"] = "ABCD-2345".into();
        assert!(
            request(&s, path, "Origin: https://ailleurs.exemple\r\n", &body, false)
                .await
                .starts_with("HTTP/1.1 403 ")
        );
        assert!(
            request(&s, path, "", &body, true).await.starts_with("HTTP/1.1 307 "),
            "jamais en clair"
        );
        let out = request(&s, path, "", &body, false).await;
        assert!(out.starts_with("HTTP/1.1 200 "), "{out}");
        let out: Value = serde_json::from_str(out.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(
            (&out["admin"], out["empreinte"].as_str()),
            (&Value::Null, Some("AB:CD"))
        );
        let client = out["client"].as_str().expect("généré");

        let args = Args::parse_from(["x", "--setup", "--config", s.target.path.to_str().unwrap()]);
        assert!(args.setup_target().is_none(), "déjà configuré");
        let cfg = Config::load(args).unwrap();
        assert!(cfg.admin_password.unwrap().verify("admin-2026"));
        assert!(cfg.password.unwrap().verify(client));
        assert!(matches!(cfg.tls, TlsMode::SelfSigned { names } if names[0] == "relais.exemple"));
        assert!(
            request(&s, path, "", &body, false).await.starts_with("HTTP/1.1 403 "),
            "une seule fois"
        );
        std::fs::remove_dir_all(&s.target.data_dir).unwrap();
    }

    #[tokio::test]
    async fn refuses_bad_answers() {
        let s = setup("refus");
        let good =
            json!({ "adresse": "192.168.1.2", "certificat": "proxy", "admin": "admin-2026", "client": "client-2026" });
        for (key, value) in [
            ("adresse", "https://relais"),
            ("adresse", ""),
            ("admin", "court"),
            ("client", "admin-2026"),
            ("certificat", ""),
            ("certificat", "fichiers"),
        ] {
            let mut body = good.clone();
            body[key] = value.into();
            assert!(s.save(&body).await.is_err(), "{key} = {value}");
        }
        let mut body = good.clone();
        body["certificat"] = "fichiers".into();
        body["cert"] = "pas un certificat".into();
        body["cle"] = "pas une clé".into();
        assert!(s.save(&body).await.is_err());
        assert!(!s.target.path.exists() && !s.target.data_dir.join("tls").exists());
        s.save(&good).await.unwrap();
        std::fs::remove_dir_all(&s.target.data_dir).unwrap();
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("relais.exemple:8443").as_deref(), Some("relais.exemple"));
        assert_eq!(host_of("[fd00::1]:8443").as_deref(), Some("fd00::1"));
        for bad in ["a b", "https://relais", "relais:", "relais:0", "relais:8443/x", ""] {
            assert_eq!(host_of(bad), None, "{bad}");
        }
        assert_eq!(shown("abcd2345"), "ABCD-2345");
        assert_eq!(new_code().len(), 8);
    }
}
