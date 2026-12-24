//! État partagé du serveur : clients connectés, demandes en attente et
//! sessions. Toutes les modifications se font sous un seul verrou, sans
//! attente asynchrone : les messages sont déposés dans des files bornées que
//! la tâche d'écriture de chaque connexion vide.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use bytes::Bytes;
use synkeus_proto::{EndReason, ErrorCode, FEATURE_MULTI_VIEWER, MAX_VIEWERS, RefuseReason, Role, ServerMsg};
use tokio::sync::{Notify, mpsc};

use crate::ids::IdRegistry;

/// Délai laissé à l'hôte pour accepter une demande.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(45);
/// Délai minimal entre deux demandes d'un même client.
pub const REQUEST_COOLDOWN: Duration = Duration::from_secs(2);

/// Files d'envoi vers une connexion.
#[derive(Clone)]
pub struct ClientTx {
    /// Messages de contrôle : jamais abandonnés (la connexion est coupée si la file déborde).
    pub ctl: mpsc::Sender<Control>,
    /// Images de l'écran : abandonnées si le destinataire ne suit pas.
    pub bin: mpsc::Sender<Bytes>,
    /// Fichiers : jamais abandonnés ; l'expéditeur attend qu'il y ait de la place.
    pub rel: mpsc::Sender<Bytes>,
    /// Coupe la connexion.
    pub kill: Arc<Notify>,
}

pub enum Control {
    Msg(ServerMsg),
    Close,
}

#[derive(Debug, Clone, PartialEq)]
enum PeerState {
    Idle,
    /// A demandé à prendre la main sur `target`.
    Requesting {
        request_id: u64,
        target: String,
    },
    /// Contrôle `host`.
    Viewing {
        host: String,
    },
    /// Partage son écran : contrôleurs en session (dans l'ordre d'arrivée)
    /// et demande en attente d'une réponse. Jamais vide (sinon : `Idle`).
    Hosting {
        viewers: Vec<String>,
        request: Option<(u64, String)>,
    },
}

struct Client {
    conn: u64,
    tx: ClientTx,
    state: PeerState,
    /// Depuis quand `state` est en vigueur.
    state_since: SystemTime,
    last_request: Option<Instant>,
    info: ClientInfo,
}

/// Ce que le tableau de bord montre d'une connexion.
#[derive(Debug, Clone)]
pub struct ClientInfo {
    /// Sel transmis au client (voir [`ServerMsg::Welcome`]).
    pub password_salt: Option<String>,
    pub name: String,
    /// Accepte plusieurs contrôleurs à la fois ([`FEATURE_MULTI_VIEWER`]).
    pub multi: bool,
    pub version: String,
    pub addr: String,
    pub since: SystemTime,
    /// Mot de passe client utilisé (`None` : fichier de configuration,
    /// serveur ouvert ou administrateur).
    pub access: Option<String>,
    /// Nom de ce mot de passe, pour le tableau de bord.
    pub access_name: String,
}

/// État du serveur pour le tableau de bord.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Overview {
    pub devices: Vec<DeviceView>,
    pub sessions: Vec<SessionView>,
    pub requests: Vec<RequestView>,
    /// Appareils auxquels un numéro a été attribué.
    pub known: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    pub version: String,
    pub addr: String,
    /// Connecté depuis (secondes depuis 1970).
    pub since: u64,
    /// Mot de passe utilisé : identifiant (s'il a été créé depuis le tableau
    /// de bord) et nom.
    pub acces_id: Option<String>,
    pub acces: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionView {
    pub viewer: String,
    pub host: String,
    pub since: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RequestView {
    pub from: String,
    pub target: String,
    pub since: u64,
}

fn unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

struct State {
    clients: HashMap<String, Client>,
    ids: IdRegistry,
    next_request: u64,
}

pub struct Hub {
    state: Mutex<State>,
    next_conn: AtomicU64,
}

fn send(tx: &ClientTx, msg: ServerMsg) {
    if tx.ctl.try_send(Control::Msg(msg)).is_err() {
        tracing::warn!("file d'envoi pleine : connexion coupée");
        tx.kill.notify_one();
    }
}

impl State {
    fn send_to(&self, id: &str, msg: ServerMsg) {
        if let Some(c) = self.clients.get(id) {
            send(&c.tx, msg);
        }
    }

    fn set_state(&mut self, id: &str, state: PeerState) {
        if let Some(c) = self.clients.get_mut(id) {
            c.state = state;
            c.state_since = SystemTime::now();
        }
    }

    fn state_of(&self, id: &str) -> Option<&PeerState> {
        self.clients.get(id).map(|c| &c.state)
    }

    fn is_multi(&self, id: &str) -> bool {
        self.clients.get(id).is_some_and(|c| c.info.multi)
    }

    /// Hôte sans contrôleur ni demande : de nouveau libre.
    fn settle(&mut self, id: &str) {
        if let Some(PeerState::Hosting { viewers, request: None }) = self.state_of(id)
            && viewers.is_empty()
        {
            self.set_state(id, PeerState::Idle);
        }
    }

    /// Retire la demande `request_id` de `from` en attente chez `host`.
    /// Renvoie vrai si elle y était.
    fn take_request(&mut self, host: &str, request_id: u64, from: &str) -> bool {
        let Some(Client {
            state: PeerState::Hosting { request, .. },
            ..
        }) = self.clients.get_mut(host)
        else {
            return false;
        };
        if request.as_ref().is_none_or(|(rid, f)| *rid != request_id || f != from) {
            return false;
        }
        *request = None;
        self.settle(host);
        true
    }

    /// Le contrôleur `viewer` quitte `host`, qui est prévenu.
    fn leave_host(&mut self, viewer: &str, host: &str, reason: EndReason) {
        let Some(Client {
            state: PeerState::Hosting { viewers, .. },
            ..
        }) = self.clients.get_mut(host)
        else {
            return;
        };
        let before = viewers.len();
        viewers.retain(|v| v != viewer);
        if viewers.len() == before {
            return;
        }
        let peer_id = self.is_multi(host).then(|| viewer.to_string());
        self.send_to(host, ServerMsg::SessionEnded { reason, peer_id });
        self.settle(host);
    }

    /// Défait ce qui liait `id` à d'autres clients, qui sont prévenus.
    fn detach(&mut self, id: &str, previous: PeerState, peer_reason: EndReason, refuse_reason: RefuseReason) {
        match previous {
            PeerState::Idle => {}
            PeerState::Requesting { request_id, target } => {
                if self.take_request(&target, request_id, id) {
                    self.send_to(&target, ServerMsg::RequestCancelled { request_id });
                }
            }
            PeerState::Viewing { host } => self.leave_host(id, &host, peer_reason),
            PeerState::Hosting { viewers, request } => {
                for viewer in viewers {
                    if self.state_of(&viewer) == Some(&PeerState::Viewing { host: id.to_string() }) {
                        self.set_state(&viewer, PeerState::Idle);
                        self.send_to(
                            &viewer,
                            ServerMsg::SessionEnded {
                                reason: peer_reason,
                                peer_id: None,
                            },
                        );
                    }
                }
                if let Some((request_id, from)) = request
                    && self.state_of(&from)
                        == Some(&PeerState::Requesting {
                            request_id,
                            target: id.to_string(),
                        })
                {
                    self.set_state(&from, PeerState::Idle);
                    self.send_to(&from, ServerMsg::ConnectRefused { reason: refuse_reason });
                }
            }
        }
    }
}

impl Hub {
    pub fn new(ids: IdRegistry) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                clients: HashMap::new(),
                ids,
                next_request: 1,
            }),
            next_conn: AtomicU64::new(1),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn next_conn_id(&self) -> u64 {
        self.next_conn.fetch_add(1, Ordering::Relaxed)
    }

    /// État actuel, trié par numéro.
    pub fn overview(&self) -> Overview {
        let st = self.lock();
        let mut ov = Overview {
            devices: Vec::new(),
            sessions: Vec::new(),
            requests: Vec::new(),
            known: st.ids.len(),
        };
        for (id, c) in &st.clients {
            ov.devices.push(DeviceView {
                id: id.clone(),
                name: c.info.name.clone(),
                version: c.info.version.clone(),
                addr: c.info.addr.clone(),
                since: unix(c.info.since),
                acces_id: c.info.access.clone(),
                acces: c.info.access_name.clone(),
            });
            match &c.state {
                PeerState::Viewing { host } => ov.sessions.push(SessionView {
                    viewer: id.clone(),
                    host: host.clone(),
                    since: unix(c.state_since),
                }),
                PeerState::Requesting { target, .. } => ov.requests.push(RequestView {
                    from: id.clone(),
                    target: target.clone(),
                    since: unix(c.state_since),
                }),
                _ => {}
            }
        }
        ov.devices.sort_by(|a, b| a.id.cmp(&b.id));
        ov.sessions.sort_by(|a, b| a.viewer.cmp(&b.viewer));
        ov.requests.sort_by(|a, b| a.from.cmp(&b.from));
        ov
    }

    pub fn online_count(&self) -> usize {
        self.lock().clients.len()
    }

    /// Inscrit une connexion et lui envoie son numéro. Une connexion plus
    /// ancienne du même appareil est remplacée.
    pub fn register(&self, device_key: &str, conn: u64, tx: ClientTx, info: ClientInfo) -> Result<String, ErrorCode> {
        let mut st = self.lock();
        let id = st.ids.id_for(device_key).map_err(|_| ErrorCode::IdSpaceFull)?;
        if let Some(old) = st.clients.remove(&id) {
            send(
                &old.tx,
                ServerMsg::Error {
                    code: ErrorCode::Replaced,
                    message: "cet appareil s'est connecté depuis une autre instance".into(),
                },
            );
            let _ = old.tx.ctl.try_send(Control::Close);
            st.detach(&id, old.state, EndReason::PeerDisconnected, RefuseReason::Offline);
        }
        send(
            &tx,
            ServerMsg::Welcome {
                id: id.clone(),
                server_version: env!("CARGO_PKG_VERSION").into(),
                features: vec![FEATURE_MULTI_VIEWER.into()],
                password_salt: info.password_salt.clone(),
            },
        );
        st.clients.insert(
            id.clone(),
            Client {
                conn,
                tx,
                state: PeerState::Idle,
                state_since: SystemTime::now(),
                last_request: None,
                info,
            },
        );
        Ok(id)
    }

    /// Déconnecte les appareils entrés avec un mot de passe supprimé ; le
    /// client affiche « mot de passe du serveur incorrect » et ne réessaie
    /// pas. Renvoie leur nombre.
    pub fn disconnect_access(&self, access: &str) -> usize {
        let st = self.lock();
        let mut n = 0;
        for c in st.clients.values().filter(|c| c.info.access.as_deref() == Some(access)) {
            send(
                &c.tx,
                ServerMsg::Error {
                    code: ErrorCode::BadServerPassword,
                    message: "mot de passe du serveur supprimé".into(),
                },
            );
            let _ = c.tx.ctl.try_send(Control::Close);
            n += 1;
        }
        n
    }

    /// Retire une connexion fermée (si elle n'a pas déjà été remplacée).
    pub fn unregister(&self, id: &str, conn: u64) {
        let mut st = self.lock();
        if st.clients.get(id).is_some_and(|c| c.conn == conn) {
            let old = st.clients.remove(id).expect("présent");
            st.detach(id, old.state, EndReason::PeerDisconnected, RefuseReason::Offline);
        }
    }

    /// Transmet une demande de prise en main. Renvoie le numéro de la demande
    /// pour que l'appelant programme son expiration.
    pub fn connect_request(&self, from: &str, target: &str) -> Option<u64> {
        let mut st = self.lock();
        let refuse = |st: &State, reason| {
            st.send_to(from, ServerMsg::ConnectRefused { reason });
            None
        };
        let now = Instant::now();
        let client = st.clients.get_mut(from)?;
        if client
            .last_request
            .is_some_and(|t| now.duration_since(t) < REQUEST_COOLDOWN)
        {
            let tx = client.tx.clone();
            send(
                &tx,
                ServerMsg::Error {
                    code: ErrorCode::RateLimited,
                    message: "patientez avant une nouvelle demande".into(),
                },
            );
            return None;
        }
        client.last_request = Some(now);
        if client.state != PeerState::Idle {
            return refuse(&st, RefuseReason::Busy);
        }
        if target == from {
            return refuse(&st, RefuseReason::SelfConnect);
        }
        let multi = st.is_multi(target);
        let request_id = st.next_request;
        let hosting = match st.state_of(target) {
            None => return refuse(&st, RefuseReason::Offline),
            Some(PeerState::Idle) => None,
            // Un hôte qui l'accepte peut recevoir un contrôleur de plus,
            // une demande à la fois.
            Some(PeerState::Hosting { viewers, request: None })
                if multi && viewers.len() < MAX_VIEWERS && !viewers.iter().any(|v| v == from) =>
            {
                Some(viewers.clone())
            }
            Some(_) => return refuse(&st, RefuseReason::Busy),
        };
        st.next_request += 1;
        st.set_state(
            from,
            PeerState::Requesting {
                request_id,
                target: target.to_string(),
            },
        );
        st.set_state(
            target,
            PeerState::Hosting {
                viewers: hosting.unwrap_or_default(),
                request: Some((request_id, from.to_string())),
            },
        );
        st.send_to(
            target,
            ServerMsg::IncomingRequest {
                request_id,
                from_id: from.to_string(),
            },
        );
        Some(request_id)
    }

    /// Fait expirer une demande restée sans réponse.
    pub fn expire_request(&self, from: &str, request_id: u64) {
        let mut st = self.lock();
        if let Some(PeerState::Requesting {
            request_id: rid,
            target,
        }) = st.state_of(from).cloned()
            && rid == request_id
        {
            st.set_state(from, PeerState::Idle);
            st.send_to(
                from,
                ServerMsg::ConnectRefused {
                    reason: RefuseReason::Timeout,
                },
            );
            if st.take_request(&target, request_id, from) {
                st.send_to(&target, ServerMsg::RequestCancelled { request_id });
            }
        }
    }

    pub fn cancel_request(&self, from: &str) {
        let mut st = self.lock();
        if let Some(previous @ PeerState::Requesting { .. }) = st.state_of(from).cloned() {
            st.set_state(from, PeerState::Idle);
            st.detach(from, previous, EndReason::PeerEnded, RefuseReason::Offline);
        }
    }

    pub fn connect_response(&self, host: &str, request_id: u64, accepted: bool, reason: Option<RefuseReason>) {
        let mut st = self.lock();
        let Some(PeerState::Hosting {
            request: Some((rid, from)),
            ..
        }) = st.state_of(host).cloned()
        else {
            return;
        };
        if rid != request_id || !st.take_request(host, request_id, &from) {
            return;
        }
        if st.state_of(&from)
            != Some(&PeerState::Requesting {
                request_id,
                target: host.to_string(),
            })
        {
            return;
        }
        if accepted {
            st.set_state(&from, PeerState::Viewing { host: host.to_string() });
            match st.clients.get_mut(host) {
                Some(Client {
                    state: PeerState::Hosting { viewers, .. },
                    ..
                }) => viewers.push(from.clone()),
                Some(c) => {
                    c.state = PeerState::Hosting {
                        viewers: vec![from.clone()],
                        request: None,
                    };
                    c.state_since = SystemTime::now();
                }
                None => return,
            }
            st.send_to(
                host,
                ServerMsg::SessionStarted {
                    role: Role::Host,
                    peer_id: from.clone(),
                },
            );
            st.send_to(
                &from,
                ServerMsg::SessionStarted {
                    role: Role::Viewer,
                    peer_id: host.to_string(),
                },
            );
            tracing::info!("session ouverte : {from} contrôle {host}");
        } else {
            let reason = match reason {
                Some(r @ (RefuseReason::WrongPassword | RefuseReason::TooManyAttempts | RefuseReason::Busy)) => r,
                _ => RefuseReason::Declined,
            };
            st.set_state(&from, PeerState::Idle);
            st.send_to(&from, ServerMsg::ConnectRefused { reason });
        }
    }

    /// Fin de session demandée par `id`. Un hôte à plusieurs contrôleurs
    /// peut n'en déconnecter qu'un (`peer`).
    pub fn end_session(&self, id: &str, peer: Option<&str>) {
        let mut st = self.lock();
        match st.state_of(id).cloned() {
            Some(PeerState::Viewing { host }) => {
                st.set_state(id, PeerState::Idle);
                st.send_to(
                    id,
                    ServerMsg::SessionEnded {
                        reason: EndReason::Ended,
                        peer_id: None,
                    },
                );
                st.leave_host(id, &host, EndReason::PeerEnded);
                tracing::info!("session terminée par {id}");
            }
            Some(PeerState::Hosting { viewers, request }) if !viewers.is_empty() => {
                let multi = st.is_multi(id);
                let leaving: Vec<String> = match peer {
                    Some(p) if multi => viewers.iter().filter(|v| *v == p).cloned().collect(),
                    _ => viewers.clone(),
                };
                if leaving.is_empty() {
                    return;
                }
                let all = leaving.len() == viewers.len();
                for viewer in &leaving {
                    if st.state_of(viewer) == Some(&PeerState::Viewing { host: id.to_string() }) {
                        st.set_state(viewer, PeerState::Idle);
                        st.send_to(
                            viewer,
                            ServerMsg::SessionEnded {
                                reason: EndReason::PeerEnded,
                                peer_id: None,
                            },
                        );
                    }
                }
                let remaining: Vec<String> = viewers.into_iter().filter(|v| !leaving.contains(v)).collect();
                if let Some(c) = st.clients.get_mut(id) {
                    c.state = PeerState::Hosting {
                        viewers: remaining,
                        request,
                    };
                }
                let peer_id = (multi && !all).then(|| leaving[0].clone());
                st.send_to(
                    id,
                    ServerMsg::SessionEnded {
                        reason: EndReason::Ended,
                        peer_id,
                    },
                );
                st.settle(id);
                tracing::info!("session terminée par {id}");
            }
            _ => {}
        }
    }

    /// Relaie un message au pair de la session, ou, pendant une demande, à
    /// l'autre appareil concerné (négociation des clés, messages courts).
    /// Un hôte à plusieurs contrôleurs désigne le destinataire (`to`).
    pub fn relay_peer(&self, from: &str, msg: serde_json::Value, to: Option<&str>) {
        let st = self.lock();
        let handshake_ok = || msg.to_string().len() <= synkeus_proto::MAX_HANDSHAKE_SIZE;
        let dest = match st.state_of(from) {
            Some(PeerState::Viewing { host }) => host.as_str(),
            Some(PeerState::Requesting { target, .. }) if handshake_ok() => target.as_str(),
            Some(PeerState::Hosting { viewers, request }) => {
                let requester = request.as_ref().map(|(_, f)| f.as_str());
                let dest = match to {
                    Some(t) if viewers.iter().any(|v| v == t) => t,
                    Some(t) if requester == Some(t) => t,
                    Some(_) => return,
                    None => match (viewers.as_slice(), requester) {
                        ([only], None) => only.as_str(),
                        ([], Some(r)) => r,
                        _ => return,
                    },
                };
                if requester == Some(dest) && !handshake_ok() {
                    return;
                }
                dest
            }
            _ => return,
        };
        st.send_to(
            dest,
            ServerMsg::Peer {
                msg,
                from: Some(from.to_string()),
            },
        );
    }

    /// Relaie un message binaire au pair. Les images sont abandonnées si le
    /// destinataire ne suit pas ; pour les autres messages, la file fiable du
    /// pair est renvoyée, et l'appelant y dépose le message en attendant.
    /// Entre le serveur et un hôte à plusieurs contrôleurs, les messages
    /// sont adressés ([`synkeus_proto::BIN_ROUTED`]).
    pub fn relay_binary(&self, from: &str, data: Bytes) -> Option<(mpsc::Sender<Bytes>, Bytes)> {
        let st = self.lock();
        let (dest, data, kind) = match st.state_of(from)? {
            PeerState::Viewing { host } => {
                let kind = *data.first()?;
                let data = if st.is_multi(host) {
                    Bytes::from(synkeus_proto::route(from, &data))
                } else {
                    data
                };
                (host.as_str(), data, kind)
            }
            PeerState::Hosting { viewers, .. } => match synkeus_proto::unroute(&data) {
                Some((to, start)) => {
                    let to = viewers.iter().find(|v| *v == to)?;
                    let data = data.slice(start..);
                    (to.as_str(), data.clone(), data[0])
                }
                None => match viewers.as_slice() {
                    [only] => (only.as_str(), data.clone(), *data.first()?),
                    _ => return None,
                },
            },
            _ => return None,
        };
        let c = st.clients.get(dest)?;
        if synkeus_proto::is_droppable(kind) {
            let _ = c.tx.bin.try_send(data);
            None
        } else {
            Some((c.tx.rel.clone(), data))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synkeus_proto::{BIN_FILE_CHUNK, BIN_FRAME_JPEG};

    struct Fake {
        id: String,
        ctl: mpsc::Receiver<Control>,
        bin: mpsc::Receiver<Bytes>,
        rel: mpsc::Receiver<Bytes>,
    }

    impl Fake {
        fn msgs(&mut self) -> Vec<ServerMsg> {
            let mut out = Vec::new();
            while let Ok(c) = self.ctl.try_recv() {
                if let Control::Msg(m) = c {
                    out.push(m);
                }
            }
            out
        }
    }

    fn hub() -> (Arc<Hub>, std::path::PathBuf) {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("synkeus-hub-{}-{n}", std::process::id()));
        let ids = IdRegistry::load(&dir.join("ids.json"), 9).unwrap();
        (Hub::new(ids), dir)
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn join(hub: &Hub, key: &str, multi: bool) -> Fake {
        let (ctl, ctl_rx) = mpsc::channel(64);
        let (bin, bin_rx) = mpsc::channel(8);
        let (rel, rel_rx) = mpsc::channel(8);
        let tx = ClientTx {
            ctl,
            bin,
            rel,
            kill: Arc::new(Notify::new()),
        };
        let info = ClientInfo {
            password_salt: None,
            name: key.into(),
            multi,
            version: "test".into(),
            addr: "test".into(),
            since: SystemTime::now(),
            access: Some(format!("acces-{}", &key[..1])),
            access_name: "Test".into(),
        };
        let key = format!("{key:0>40}");
        let id = hub.register(&key, hub.next_conn_id(), tx, info).unwrap();
        let mut fake = Fake {
            id,
            ctl: ctl_rx,
            bin: bin_rx,
            rel: rel_rx,
        };
        assert!(matches!(fake.msgs()[..], [ServerMsg::Welcome { .. }]));
        fake
    }

    /// `viewer` demande `host`, qui accepte.
    fn connect(hub: &Hub, viewer: &mut Fake, host: &mut Fake) {
        let rid = hub.connect_request(&viewer.id, &host.id).expect("demande transmise");
        assert!(matches!(&host.msgs()[..], [ServerMsg::IncomingRequest { request_id, .. }] if *request_id == rid));
        hub.connect_response(&host.id, rid, true, None);
        assert!(matches!(
            &viewer.msgs()[..],
            [ServerMsg::SessionStarted { role: Role::Viewer, .. }]
        ));
        assert!(
            matches!(&host.msgs()[..], [ServerMsg::SessionStarted { role: Role::Host, peer_id }] if *peer_id == viewer.id)
        );
    }

    fn peer_from(msgs: &[ServerMsg]) -> Vec<Option<String>> {
        msgs.iter()
            .filter_map(|m| match m {
                ServerMsg::Peer { from, .. } => Some(from.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn several_viewers() {
        let (hub, dir) = hub();
        let mut host = join(&hub, "hote", true);
        let mut a = join(&hub, "a", false);
        let mut b = join(&hub, "b", false);
        connect(&hub, &mut a, &mut host);
        // Pendant la session, une deuxième demande arrive.
        let rid = hub.connect_request(&b.id, &host.id).unwrap();
        assert!(matches!(&host.msgs()[..], [ServerMsg::IncomingRequest { .. }]));
        // Négociation avec le demandeur, pendant que le premier contrôle.
        hub.relay_peer(&b.id, serde_json::json!({"handshake": 1}), None);
        assert_eq!(peer_from(&host.msgs()), [Some(b.id.clone())]);
        hub.relay_peer(&host.id, serde_json::json!({"handshake": 2}), Some(&b.id));
        assert_eq!(peer_from(&b.msgs()), [Some(host.id.clone())]);
        assert!(a.msgs().is_empty());
        // Sans destinataire, avec un contrôleur et une demande : ambigu, abandonné.
        hub.relay_peer(&host.id, serde_json::json!({}), None);
        assert!(a.msgs().is_empty() && b.msgs().is_empty());
        hub.connect_response(&host.id, rid, true, None);
        assert!(matches!(&b.msgs()[..], [ServerMsg::SessionStarted { .. }]));
        assert!(matches!(&host.msgs()[..], [ServerMsg::SessionStarted { peer_id, .. }] if *peer_id == b.id));
        assert_eq!(hub.overview().sessions.len(), 2);

        // Messages adressés.
        hub.relay_peer(&host.id, serde_json::json!({}), Some(&a.id));
        assert_eq!(a.msgs().len(), 1);
        assert!(b.msgs().is_empty());
        hub.relay_peer(&b.id, serde_json::json!({}), None);
        assert_eq!(peer_from(&host.msgs()), [Some(b.id.clone())]);

        // Binaire : adressé par l'hôte, marqué de l'expéditeur vers l'hôte.
        let frame = synkeus_proto::route(&b.id, &[BIN_FRAME_JPEG, 9]);
        assert!(hub.relay_binary(&host.id, Bytes::from(frame)).is_none());
        assert_eq!(&b.bin.try_recv().unwrap()[..], &[BIN_FRAME_JPEG, 9]);
        assert!(a.bin.try_recv().is_err());
        let (rel, data) = hub
            .relay_binary(&a.id, Bytes::from_static(&[BIN_FILE_CHUNK, 7]))
            .unwrap();
        rel.try_send(data).unwrap();
        let got = host.rel.try_recv().unwrap();
        let (from, start) = synkeus_proto::unroute(&got).unwrap();
        assert_eq!((from, &got[start..]), (a.id.as_str(), &[BIN_FILE_CHUNK, 7][..]));
        // Non adressé avec deux contrôleurs : abandonné.
        assert!(
            hub.relay_binary(&host.id, Bytes::from_static(&[BIN_FRAME_JPEG]))
                .is_none()
        );
        assert!(a.bin.try_recv().is_err() && b.bin.try_recv().is_err());

        // L'hôte déconnecte un contrôleur : l'autre reste.
        hub.end_session(&host.id, Some(&a.id));
        assert!(matches!(
            &a.msgs()[..],
            [ServerMsg::SessionEnded {
                reason: EndReason::PeerEnded,
                ..
            }]
        ));
        assert!(matches!(
            &host.msgs()[..],
            [ServerMsg::SessionEnded { reason: EndReason::Ended, peer_id: Some(p) }] if *p == a.id
        ));
        assert!(b.msgs().is_empty());
        // Le second part de lui-même : l'hôte est de nouveau libre.
        hub.end_session(&b.id, None);
        assert!(matches!(
            &b.msgs()[..],
            [ServerMsg::SessionEnded {
                reason: EndReason::Ended,
                ..
            }]
        ));
        assert!(matches!(
            &host.msgs()[..],
            [ServerMsg::SessionEnded { reason: EndReason::PeerEnded, peer_id: Some(p) }] if *p == b.id
        ));
        assert!(hub.overview().sessions.is_empty());
        let d = join(&hub, "d", false);
        assert!(hub.connect_request(&d.id, &host.id).is_some(), "hôte libre");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn host_leaves_ends_everything() {
        let (hub, dir) = hub();
        let mut host = join(&hub, "hote", true);
        let mut a = join(&hub, "a", false);
        let mut b = join(&hub, "b", false);
        let mut c = join(&hub, "c", false);
        connect(&hub, &mut a, &mut host);
        connect(&hub, &mut b, &mut host);
        hub.connect_request(&c.id, &host.id).unwrap();
        host.msgs();
        let conn = hub.lock().clients[&host.id].conn;
        hub.unregister(&host.id, conn);
        for v in [&mut a, &mut b] {
            assert!(matches!(
                &v.msgs()[..],
                [ServerMsg::SessionEnded {
                    reason: EndReason::PeerDisconnected,
                    ..
                }]
            ));
        }
        assert!(matches!(
            &c.msgs()[..],
            [ServerMsg::ConnectRefused {
                reason: RefuseReason::Offline
            }]
        ));
        assert!(hub.overview().sessions.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deleted_password_disconnects() {
        let (hub, dir) = hub();
        let mut a1 = join(&hub, "a1", false);
        let mut a2 = join(&hub, "a2", false);
        let mut b = join(&hub, "b", false);
        for f in [&mut a1, &mut a2, &mut b] {
            f.msgs();
        }
        assert_eq!(hub.overview().devices[0].acces, "Test");
        assert_eq!(hub.disconnect_access("acces-a"), 2);
        for f in [&mut a1, &mut a2] {
            assert!(matches!(
                &f.msgs()[..],
                [ServerMsg::Error {
                    code: ErrorCode::BadServerPassword,
                    ..
                }]
            ));
        }
        assert!(b.msgs().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn host_ends_all() {
        let (hub, dir) = hub();
        let mut host = join(&hub, "hote", true);
        let mut a = join(&hub, "a", false);
        let mut b = join(&hub, "b", false);
        connect(&hub, &mut a, &mut host);
        connect(&hub, &mut b, &mut host);
        hub.end_session(&host.id, None);
        assert!(matches!(
            &host.msgs()[..],
            [ServerMsg::SessionEnded { peer_id: None, .. }]
        ));
        assert_eq!(a.msgs().len(), 1);
        assert_eq!(b.msgs().len(), 1);
        assert!(hub.overview().sessions.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Un hôte d'une version précédente : un seul contrôleur, messages inchangés.
    #[test]
    fn single_viewer_host() {
        let (hub, dir) = hub();
        let mut host = join(&hub, "hote", false);
        let mut a = join(&hub, "a", false);
        let mut b = join(&hub, "b", false);
        connect(&hub, &mut a, &mut host);
        assert!(hub.connect_request(&b.id, &host.id).is_none());
        assert!(matches!(
            &b.msgs()[..],
            [ServerMsg::ConnectRefused {
                reason: RefuseReason::Busy
            }]
        ));
        hub.relay_peer(&host.id, serde_json::json!({}), None);
        assert_eq!(a.msgs().len(), 1);
        // Binaire brut dans les deux sens.
        assert!(
            hub.relay_binary(&host.id, Bytes::from_static(&[BIN_FRAME_JPEG, 1]))
                .is_none()
        );
        assert_eq!(&a.bin.try_recv().unwrap()[..], &[BIN_FRAME_JPEG, 1]);
        assert!(
            hub.relay_binary(&a.id, Bytes::from_static(&[BIN_FRAME_JPEG, 2]))
                .is_none()
        );
        assert_eq!(&host.bin.try_recv().unwrap()[..], &[BIN_FRAME_JPEG, 2]);
        hub.end_session(&a.id, None);
        a.msgs();
        assert!(matches!(
            &host.msgs()[..],
            [ServerMsg::SessionEnded { peer_id: None, .. }]
        ));
        let c = join(&hub, "c", false);
        assert!(hub.connect_request(&c.id, &host.id).is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn limits() {
        let (hub, dir) = hub();
        let mut host = join(&hub, "hote", true);
        let mut viewers: Vec<Fake> = (0..MAX_VIEWERS).map(|i| join(&hub, &format!("v{i}"), false)).collect();
        for v in &mut viewers {
            // Le délai entre deux demandes vaut pour chaque demandeur, pas pour l'hôte.
            connect(&hub, v, &mut host);
        }
        let mut extra = join(&hub, "x", false);
        assert!(hub.connect_request(&extra.id, &host.id).is_none());
        assert!(matches!(
            &extra.msgs()[..],
            [ServerMsg::ConnectRefused {
                reason: RefuseReason::Busy
            }]
        ));
        // Un contrôleur ne peut pas demander une deuxième fois le même hôte.
        let v = &viewers[0];
        assert!(hub.connect_request(&v.id, &host.id).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
