//! Une connexion WebSocket d'un client (aiguillée par [`crate::http`]).

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use synkeus_proto::{ClientMsg, ErrorCode, MAX_MESSAGE_SIZE, PROTOCOL_VERSION, ServerMsg};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Notify, mpsc};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::access::{ClientPasswords, Grant};
use crate::hub::{ClientInfo, ClientTx, Control, Hub, REQUEST_TIMEOUT};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const PING_INTERVAL: Duration = Duration::from_secs(20);
/// Sans aucun message (y compris les pongs) pendant ce délai, la connexion est coupée.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_TEXT_SIZE: usize = 1024 * 1024;

/// `preauth` : client déjà authentifié (navigateur connecté au tableau de
/// bord), dispensé du mot de passe du serveur.
pub async fn serve<S>(stream: S, addr: String, hub: Arc<Hub>, passwords: Arc<ClientPasswords>, preauth: bool)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let ws_cfg = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_SIZE))
        .max_frame_size(Some(MAX_MESSAGE_SIZE));
    let ws = match timeout(
        HANDSHAKE_TIMEOUT,
        tokio_tungstenite::accept_async_with_config(stream, Some(ws_cfg)),
    )
    .await
    {
        Ok(Ok(ws)) => ws,
        Ok(Err(e)) => return tracing::debug!("{addr} : poignée de main WebSocket échouée : {e}"),
        Err(_) => return tracing::debug!("{addr} : poignée de main WebSocket trop lente"),
    };
    let (mut sink, mut stream) = ws.split();

    // Premier message : Hello.
    let hello = match timeout(HANDSHAKE_TIMEOUT, stream.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => serde_json::from_str::<ClientMsg>(&text).ok(),
        _ => None,
    };
    let reject = |code, message: &str| {
        let msg = ServerMsg::Error {
            code,
            message: message.into(),
        };
        Message::text(serde_json::to_string(&msg).expect("sérialisable"))
    };
    let Some(ClientMsg::Hello {
        protocol,
        device_key,
        server_password,
        client_version,
        name,
        features,
    }) = hello
    else {
        let _ = sink.send(reject(ErrorCode::BadRequest, "message Hello attendu")).await;
        return;
    };
    if protocol != PROTOCOL_VERSION {
        let msg =
            format!("protocole {protocol} non pris en charge (serveur : {PROTOCOL_VERSION}) : mettez à jour SynKeus");
        let _ = sink.send(reject(ErrorCode::ProtocolMismatch, &msg)).await;
        let _ = sink.close().await;
        return;
    }
    let grant = if preauth {
        Some(Grant {
            id: None,
            name: "Administration".into(),
            salt: None,
        })
    } else {
        let given = server_password.unwrap_or_default();
        crate::secret::run(move || passwords.check(&given)).await
    };
    let Some(grant) = grant else {
        tracing::warn!("{addr} : mot de passe du serveur incorrect");
        // Ralentit les essais en série.
        tokio::time::sleep(Duration::from_secs(1)).await;
        let _ = sink
            .send(reject(
                ErrorCode::BadServerPassword,
                "mot de passe du serveur incorrect",
            ))
            .await;
        let _ = sink.close().await;
        return;
    };
    if !(32..=256).contains(&device_key.len()) || !device_key.bytes().all(|b| b.is_ascii_alphanumeric()) {
        let _ = sink
            .send(reject(ErrorCode::BadRequest, "clé d'appareil invalide"))
            .await;
        return;
    }

    let (ctl_tx, mut ctl_rx) = mpsc::channel::<Control>(1024);
    let (bin_tx, mut bin_rx) = mpsc::channel::<Bytes>(8);
    let (rel_tx, mut rel_rx) = mpsc::channel::<Bytes>(16);
    let kill = Arc::new(Notify::new());
    let conn = hub.next_conn_id();
    let tx = ClientTx {
        ctl: ctl_tx,
        bin: bin_tx,
        rel: rel_tx,
        kill: kill.clone(),
    };
    let info = ClientInfo {
        password_salt: grant.salt,
        name: synkeus_proto::clean_name(name.as_deref().unwrap_or("")),
        multi: features.iter().any(|f| f == synkeus_proto::FEATURE_MULTI_VIEWER),
        version: client_version.chars().take(32).collect(),
        addr: addr.clone(),
        since: std::time::SystemTime::now(),
        access: grant.id,
        access_name: grant.name,
    };
    let id = match hub.register(&device_key, conn, tx, info) {
        Ok(id) => id,
        Err(code) => {
            let _ = sink
                .send(reject(code, "plus aucun numéro disponible sur ce serveur"))
                .await;
            let _ = sink.close().await;
            return;
        }
    };
    tracing::info!(
        "{addr} : appareil {id} connecté (client {client_version}, {} en ligne)",
        hub.online_count()
    );

    // Écriture : messages de contrôle en priorité ; images et fichiers se
    // partagent ensuite la bande passante (sans ordre fixe, pour qu'un gros
    // transfert ne fige pas l'écran) ; pings réguliers.
    let writer = tokio::spawn(async move {
        let mut ping = tokio::time::interval(PING_INTERVAL);
        ping.tick().await;
        loop {
            let msg = tokio::select! {
                biased;
                ctl = ctl_rx.recv() => match ctl {
                    Some(Control::Msg(m)) => Message::text(serde_json::to_string(&m).expect("sérialisable")),
                    Some(Control::Close) | None => break,
                },
                data = async {
                    tokio::select! {
                        Some(bin) = bin_rx.recv() => Message::Binary(bin),
                        Some(rel) = rel_rx.recv() => Message::Binary(rel),
                        _ = ping.tick() => Message::Ping(Bytes::new()),
                    }
                } => data,
            };
            if sink.send(msg).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });

    // Lecture.
    loop {
        let next = tokio::select! {
            next = timeout(IDLE_TIMEOUT, stream.next()) => next,
            _ = kill.notified() => break,
        };
        let msg = match next {
            Ok(Some(Ok(msg))) => msg,
            Ok(Some(Err(e))) => {
                tracing::debug!("{id} : erreur de lecture : {e}");
                break;
            }
            Ok(None) => break,
            Err(_) => {
                tracing::info!("{id} : inactif, connexion coupée");
                break;
            }
        };
        match msg {
            Message::Text(text) if text.len() <= MAX_TEXT_SIZE => match serde_json::from_str::<ClientMsg>(&text) {
                Ok(m) => dispatch(&hub, &id, m),
                Err(e) => tracing::debug!("{id} : message invalide : {e}"),
            },
            Message::Binary(data) => {
                if let Some((rel, data)) = hub.relay_binary(&id, data) {
                    // Attendre ici ralentit l'expéditeur au rythme du destinataire.
                    tokio::select! {
                        _ = rel.send(data) => {}
                        _ = kill.notified() => break,
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    hub.unregister(&id, conn);
    writer.abort();
    tracing::info!("appareil {id} déconnecté ({} en ligne)", hub.online_count());
}

fn dispatch(hub: &Arc<Hub>, id: &str, msg: ClientMsg) {
    match msg {
        ClientMsg::Hello { .. } => {}
        ClientMsg::ConnectRequest { target_id } => {
            let target = synkeus_proto::normalize_id(&target_id);
            if let Some(request_id) = hub.connect_request(id, &target) {
                tracing::info!("{id} demande à prendre la main sur {target}");
                let hub = hub.clone();
                let from = id.to_string();
                tokio::spawn(async move {
                    tokio::time::sleep(REQUEST_TIMEOUT).await;
                    hub.expire_request(&from, request_id);
                });
            }
        }
        ClientMsg::CancelRequest => hub.cancel_request(id),
        ClientMsg::ConnectResponse {
            request_id,
            accepted,
            reason,
        } => hub.connect_response(id, request_id, accepted, reason),
        ClientMsg::EndSession { peer } => hub.end_session(id, peer.as_deref()),
        ClientMsg::Peer { msg, to } => hub.relay_peer(id, msg, to.as_deref()),
    }
}
