use crate::{
    Results,
    config::Config,
    log::{Event, Logger},
    policy::Principal,
    security::Security,
};
use afds_protocol::{
    Capability, ClientMessage, Decision, DeviceStatusEntry, ErrorCode, MAX_CONTROL_BYTES,
    MAX_MEDIA_BYTES, PENDING_SECONDS, PROTOCOL_VERSION, Role, SESSION_SECONDS, Scope,
    ServerMessage, SessionInfo, StopReason,
};
use futures_util::{SinkExt, StreamExt};
use std::{
    collections::HashMap,
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UnixListener},
    sync::{Semaphore, mpsc, watch},
    time::{self, MissedTickBehavior},
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async_with_config,
    tungstenite::{
        Message,
        handshake::server::{ErrorResponse, Request, Response},
        http::{StatusCode, Uri},
        protocol::WebSocketConfig,
    },
};

const MAX_CONTROL_CONNECTIONS: usize = 64;
const MAX_PENDING_HANDSHAKES: usize = 128;
const MAX_PENDING: usize = 32;
const MAX_SESSIONS: usize = 64;
const CONTROL_OUTBOX: usize = 32;
const MEDIA_QUEUE: usize = 16;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const SEND_TIMEOUT: Duration = Duration::from_secs(1);
const HEALTH_SOCKET: &str = "health.sock";

enum Route {
    Control,
    Media { session_id: String },
}

struct Pending {
    authorization_id: String,
    request_id: String,
    client_id: String,
    device_id: String,
    scopes: Vec<Scope>,
    deadline: Instant,
}

struct MediaBinding {
    media_id: String,
    principal: Principal,
    leaf: Arc<Vec<u8>>,
    tx: mpsc::Sender<Vec<u8>>,
    cancel: watch::Sender<bool>,
}

struct Session {
    id: String,
    client_id: String,
    device_id: String,
    deadline: Instant,
    client_media: Option<MediaBinding>,
    device_media: Option<MediaBinding>,
}

#[derive(Clone)]
struct Peer {
    connection_id: String,
    principal: Principal,
    leaf: Arc<Vec<u8>>,
    tx: mpsc::Sender<ServerMessage>,
}

#[derive(Default)]
struct State {
    peers: HashMap<String, Peer>,
    devices: HashMap<String, Vec<Capability>>,
    pending: HashMap<String, Pending>,
    sessions: HashMap<String, Session>,
}

impl State {
    fn control_matches(&self, principal: &Principal, connection_id: &str) -> bool {
        self.peers
            .get(&principal.id)
            .is_some_and(|peer| peer.connection_id == connection_id && peer.principal == *principal)
    }

    fn try_send(&self, identity: &str, message: ServerMessage) -> Result<(), ErrorCode> {
        let peer = self
            .peers
            .get(identity)
            .ok_or(ErrorCode::DeviceUnavailable)?;
        peer.tx
            .try_send(message)
            .map_err(|_| ErrorCode::ConnectionLimit)
    }

    fn notify(&self, identity: &str, message: ServerMessage) {
        if let Some(peer) = self.peers.get(identity) {
            let _ = peer.tx.try_send(message);
        }
    }

    fn stop_session(&mut self, session_id: &str, reason: StopReason, logger: &Logger) -> bool {
        let Some(session) = self.sessions.remove(session_id) else {
            return false;
        };
        let message = ServerMessage::SessionStopped {
            v: PROTOCOL_VERSION,
            session_id: session.id.clone(),
            reason,
        };
        self.notify(&session.client_id, message.clone());
        self.notify(&session.device_id, message);
        for slot in [session.client_media, session.device_media]
            .into_iter()
            .flatten()
        {
            // watch is not a bounded FIFO: this cancellation cannot be lost
            // behind a full media data queue. Dropping `slot` also closes its
            // data sender.
            let _ = slot.cancel.send_replace(true);
        }
        let _ = logger.record(Event::SessionStopped);
        true
    }
}

#[derive(Clone)]
pub struct Runtime {
    logger: Arc<Logger>,
    security_tx: watch::Sender<Arc<Security>>,
    state: Arc<Mutex<State>>,
}

impl Runtime {
    fn new(logger: Arc<Logger>, security: Arc<Security>) -> Self {
        let (security_tx, _) = watch::channel(security);
        Self {
            logger,
            security_tx,
            state: Arc::new(Mutex::new(State::default())),
        }
    }

    pub fn security(&self) -> Arc<Security> {
        self.security_tx.borrow().clone()
    }

    fn record(&self, event: Event) {
        let _ = self.logger.record(event);
    }

    fn register_control(
        &self,
        principal: Principal,
        leaf: Arc<Vec<u8>>,
        tx: mpsc::Sender<ServerMessage>,
    ) -> Result<String, ErrorCode> {
        let mut state = self.state.lock().map_err(|_| ErrorCode::Internal)?;
        // Lock order is state -> watch everywhere: a concurrent reload takes
        // the state lock before publishing its new security snapshot.
        let security = self.security();
        if !security.policy.allows_pin(&principal, &leaf) {
            return Err(ErrorCode::Forbidden);
        }
        if state.peers.contains_key(&principal.id) {
            return Err(ErrorCode::IdentityAlreadyConnected);
        }
        if state.peers.len() >= MAX_CONTROL_CONNECTIONS {
            return Err(ErrorCode::ConnectionLimit);
        }
        let connection_id = random_hex(16).map_err(|_| ErrorCode::Internal)?;
        state.peers.insert(
            principal.id.clone(),
            Peer {
                connection_id: connection_id.clone(),
                principal,
                leaf,
                tx,
            },
        );
        drop(state);
        self.record(Event::ControlConnected);
        Ok(connection_id)
    }

    fn unregister_control(&self, identity: &str, connection_id: &str, role: Role) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state
            .peers
            .get(identity)
            .is_none_or(|peer| peer.connection_id != connection_id)
        {
            return;
        }
        state.peers.remove(identity);
        state.devices.remove(identity);
        let pending_ids: Vec<_> = state
            .pending
            .iter()
            .filter(|(_, pending)| pending.client_id == identity || pending.device_id == identity)
            .map(|(id, _)| id.clone())
            .collect();
        for id in pending_ids {
            if let Some(pending) = state.pending.remove(&id)
                && pending.device_id == identity
            {
                state.notify(
                    &pending.client_id,
                    ServerMessage::Error {
                        v: PROTOCOL_VERSION,
                        code: ErrorCode::DeviceUnavailable,
                        request_id: Some(pending.request_id),
                    },
                );
            }
        }
        let session_ids: Vec<_> = state
            .sessions
            .iter()
            .filter(|(_, session)| session.client_id == identity || session.device_id == identity)
            .map(|(id, _)| id.clone())
            .collect();
        let reason = if role == Role::Device {
            StopReason::DeviceDisconnected
        } else {
            StopReason::ClientDisconnected
        };
        for id in session_ids {
            state.stop_session(&id, reason.clone(), &self.logger);
        }
        drop(state);
        self.record(Event::ControlDisconnected);
    }

    fn connection_is_current(
        &self,
        principal: &Principal,
        leaf: &[u8],
        connection_id: &str,
    ) -> bool {
        let Ok(state) = self.state.lock() else {
            return false;
        };
        let security = self.security();
        security.policy.allows_pin(principal, leaf)
            && state.control_matches(principal, connection_id)
            && state
                .peers
                .get(&principal.id)
                .is_some_and(|peer| peer.leaf.as_slice() == leaf)
    }

    fn handle_control(
        &self,
        principal: &Principal,
        connection_id: &str,
        message: ClientMessage,
    ) -> Result<(), ErrorCode> {
        let now = Instant::now();
        let mut state = self.state.lock().map_err(|_| ErrorCode::Internal)?;
        if !state.control_matches(principal, connection_id) {
            return Err(ErrorCode::Forbidden);
        }
        match message {
            ClientMessage::Hello { .. } => Err(ErrorCode::AlreadyInitialized),
            ClientMessage::DeviceReady { capabilities, .. } => {
                if principal.role != Role::Device {
                    return Err(ErrorCode::Forbidden);
                }
                state.devices.insert(principal.id.clone(), capabilities);
                Ok(())
            }
            ClientMessage::DeviceStatus { request_id, .. } => {
                if principal.role != Role::Client {
                    return Err(ErrorCode::Forbidden);
                }
                let policy = self.security().policy.clone();
                let mut ids: Vec<_> = policy
                    .device_ids()
                    .filter(|device| policy.permits(&principal.id, device))
                    .map(str::to_owned)
                    .collect();
                ids.sort();
                let devices = ids
                    .into_iter()
                    .map(|device_id| DeviceStatusEntry {
                        online: state.peers.contains_key(&device_id),
                        capabilities: state.devices.get(&device_id).cloned().unwrap_or_default(),
                        device_id,
                    })
                    .collect();
                state.try_send(
                    &principal.id,
                    ServerMessage::DeviceStatus {
                        v: PROTOCOL_VERSION,
                        request_id,
                        devices,
                    },
                )
            }
            ClientMessage::SessionRequest {
                request_id,
                device_id,
                scopes,
                ..
            } => {
                if principal.role != Role::Client {
                    return Err(ErrorCode::Forbidden);
                }
                let policy = self.security().policy.clone();
                if !policy.permits(&principal.id, &device_id) {
                    return Err(ErrorCode::UnknownDevice);
                }
                let capabilities = state.devices.get(&device_id).cloned().unwrap_or_default();
                let scopes_supported = !scopes.is_empty()
                    && scopes
                        .iter()
                        .all(|scope| capabilities.contains(&scope.capability()));
                if !state.peers.contains_key(&device_id) || !scopes_supported {
                    return Err(ErrorCode::DeviceUnavailable);
                }
                // The agent has one shared slot. Reserve it under the same
                // mutex that inserts the pending request and promotes it.
                if state.pending.values().any(|p| p.device_id == device_id)
                    || state.sessions.values().any(|s| s.device_id == device_id)
                {
                    return Err(ErrorCode::DeviceBusy);
                }
                if state.pending.len() >= MAX_PENDING {
                    return Err(ErrorCode::TooManyPending);
                }
                let authorization_id = random_hex(16).map_err(|_| ErrorCode::Internal)?;
                let expires_in_ms = PENDING_SECONDS * 1000;
                let pending = Pending {
                    authorization_id: authorization_id.clone(),
                    request_id: request_id.clone(),
                    client_id: principal.id.clone(),
                    device_id: device_id.clone(),
                    scopes: scopes.clone(),
                    deadline: now + Duration::from_secs(PENDING_SECONDS),
                };
                state.try_send(
                    &principal.id,
                    ServerMessage::SessionPending {
                        v: PROTOCOL_VERSION,
                        request_id: request_id.clone(),
                        authorization_id: authorization_id.clone(),
                        expires_in_ms,
                    },
                )?;
                if state
                    .peers
                    .get(&device_id)
                    .ok_or(ErrorCode::DeviceUnavailable)?
                    .tx
                    .try_send(ServerMessage::SessionRequested {
                        v: PROTOCOL_VERSION,
                        authorization_id: authorization_id.clone(),
                        client_id: principal.id.clone(),
                        scopes,
                        expires_in_ms,
                    })
                    .is_err()
                {
                    state.notify(
                        &principal.id,
                        ServerMessage::Error {
                            v: PROTOCOL_VERSION,
                            code: ErrorCode::DeviceUnavailable,
                            request_id: Some(request_id),
                        },
                    );
                    return Ok(());
                }
                state.pending.insert(authorization_id, pending);
                drop(state);
                self.record(Event::SessionPending);
                Ok(())
            }
            ClientMessage::SessionDecide {
                authorization_id,
                decision,
                ..
            } => {
                if principal.role != Role::Device {
                    return Err(ErrorCode::Forbidden);
                }
                let pending = state
                    .pending
                    .get(&authorization_id)
                    .ok_or(ErrorCode::UnknownAuthorization)?;
                if pending.device_id != principal.id {
                    return Err(ErrorCode::Forbidden);
                }
                if now >= pending.deadline {
                    let expired = state.pending.remove(&authorization_id).unwrap();
                    let message = ServerMessage::SessionExpired {
                        v: PROTOCOL_VERSION,
                        request_id: expired.request_id,
                        authorization_id: expired.authorization_id,
                    };
                    state.notify(&expired.client_id, message.clone());
                    state.notify(&expired.device_id, message);
                    return Err(ErrorCode::Expired);
                }
                let pending = state.pending.remove(&authorization_id).unwrap();
                match decision {
                    Decision::Deny => {
                        state.notify(
                            &pending.client_id,
                            ServerMessage::SessionDenied {
                                v: PROTOCOL_VERSION,
                                request_id: pending.request_id,
                                authorization_id: pending.authorization_id,
                            },
                        );
                        drop(state);
                        self.record(Event::SessionDenied);
                        Ok(())
                    }
                    Decision::Approve => {
                        if state.sessions.len() >= MAX_SESSIONS {
                            state.notify(
                                &pending.client_id,
                                ServerMessage::Error {
                                    v: PROTOCOL_VERSION,
                                    code: ErrorCode::ConnectionLimit,
                                    request_id: Some(pending.request_id),
                                },
                            );
                            return Err(ErrorCode::ConnectionLimit);
                        }
                        if !state.peers.contains_key(&pending.client_id)
                            || !state.peers.contains_key(&pending.device_id)
                        {
                            state.notify(
                                &pending.client_id,
                                ServerMessage::Error {
                                    v: PROTOCOL_VERSION,
                                    code: ErrorCode::DeviceUnavailable,
                                    request_id: Some(pending.request_id),
                                },
                            );
                            return Err(ErrorCode::DeviceUnavailable);
                        }
                        let session_id = random_hex(32).map_err(|_| ErrorCode::Internal)?;
                        let expires_in_ms = SESSION_SECONDS * 1000;
                        state.sessions.insert(
                            session_id.clone(),
                            Session {
                                id: session_id.clone(),
                                client_id: pending.client_id.clone(),
                                device_id: pending.device_id.clone(),
                                deadline: now + Duration::from_secs(SESSION_SECONDS),
                                client_media: None,
                                device_media: None,
                            },
                        );
                        let message = ServerMessage::SessionApproved {
                            v: PROTOCOL_VERSION,
                            authorization_id,
                            session: SessionInfo {
                                session_id: session_id.clone(),
                                device_id: pending.device_id.clone(),
                                client_id: pending.client_id.clone(),
                                scopes: pending.scopes,
                                expires_in_ms,
                            },
                        };
                        if let Err(error) = state.try_send(&pending.client_id, message.clone()) {
                            state.sessions.remove(&session_id);
                            return Err(error);
                        }
                        if let Err(error) = state.try_send(&pending.device_id, message) {
                            state.stop_session(
                                &session_id,
                                StopReason::DeviceDisconnected,
                                &self.logger,
                            );
                            return Err(error);
                        }
                        drop(state);
                        self.record(Event::SessionApproved);
                        Ok(())
                    }
                }
            }
            ClientMessage::SessionStop { session_id, .. } => {
                let Some(session) = state.sessions.get(&session_id) else {
                    return Err(ErrorCode::UnknownSession);
                };
                let participant = match principal.role {
                    Role::Client => session.client_id == principal.id,
                    Role::Device => session.device_id == principal.id,
                };
                if !participant {
                    return Err(ErrorCode::Forbidden);
                }
                state.stop_session(&session_id, StopReason::StopRequested, &self.logger);
                Ok(())
            }
        }
    }

    fn attach_media(
        &self,
        session_id: &str,
        principal: &Principal,
        leaf: Arc<Vec<u8>>,
        tx: mpsc::Sender<Vec<u8>>,
        cancel: watch::Sender<bool>,
    ) -> Result<String, ErrorCode> {
        let media_id = random_hex(16).map_err(|_| ErrorCode::Internal)?;
        let now = Instant::now();
        let mut state = self.state.lock().map_err(|_| ErrorCode::Internal)?;
        // Re-check the actual TLS leaf against the current snapshot while
        // holding the state lock. A media handshake can outlive a reload that
        // removed its pin even when another pin of the same identity remains.
        let security = self.security();
        if !security.policy.allows_pin(principal, &leaf) {
            return Err(ErrorCode::Forbidden);
        }
        let expired = state
            .sessions
            .get(session_id)
            .is_some_and(|session| now >= session.deadline);
        if expired {
            state.stop_session(session_id, StopReason::Expired, &self.logger);
            return Err(ErrorCode::Expired);
        }
        let session = state
            .sessions
            .get_mut(session_id)
            .ok_or(ErrorCode::UnknownSession)?;
        let slot = match principal.role {
            Role::Client if session.client_id == principal.id => &mut session.client_media,
            Role::Device if session.device_id == principal.id => &mut session.device_media,
            _ => return Err(ErrorCode::Forbidden),
        };
        if slot.is_some() {
            return Err(ErrorCode::IdentityAlreadyConnected);
        }
        *slot = Some(MediaBinding {
            media_id: media_id.clone(),
            principal: principal.clone(),
            leaf,
            tx,
            cancel,
        });
        Ok(media_id)
    }

    fn detach_media(&self, session_id: &str, principal: &Principal, media_id: &str) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let attached = state.sessions.get(session_id).is_some_and(|session| {
            let slot = match principal.role {
                Role::Client => session
                    .client_media
                    .as_ref()
                    .filter(|_| session.client_id == principal.id),
                Role::Device => session
                    .device_media
                    .as_ref()
                    .filter(|_| session.device_id == principal.id),
            };
            slot.is_some_and(|media| media.media_id == media_id && media.principal == *principal)
        });
        if !attached {
            return;
        }
        let reason = if principal.role == Role::Device {
            StopReason::DeviceDisconnected
        } else {
            StopReason::ClientDisconnected
        };
        state.stop_session(session_id, reason, &self.logger);
    }

    fn relay(
        &self,
        session_id: &str,
        principal: &Principal,
        media_id: &str,
        data: Vec<u8>,
    ) -> Result<(), ErrorCode> {
        let now = Instant::now();
        let mut state = self.state.lock().map_err(|_| ErrorCode::Internal)?;
        let expired = state
            .sessions
            .get(session_id)
            .is_some_and(|session| now >= session.deadline);
        if expired {
            state.stop_session(session_id, StopReason::Expired, &self.logger);
            return Err(ErrorCode::Expired);
        }
        let session = state
            .sessions
            .get_mut(session_id)
            .ok_or(ErrorCode::UnknownSession)?;
        let sender_matches = |sender: &Option<MediaBinding>| {
            sender
                .as_ref()
                .is_some_and(|media| media.media_id == media_id && media.principal == *principal)
        };
        let (target, target_role) = match principal.role {
            Role::Client
                if session.client_id == principal.id && sender_matches(&session.client_media) =>
            {
                (session.device_media.as_ref(), Role::Device)
            }
            Role::Device
                if session.device_id == principal.id && sender_matches(&session.device_media) =>
            {
                (session.client_media.as_ref(), Role::Client)
            }
            _ => return Err(ErrorCode::Forbidden),
        };
        let outcome = match target {
            None => return Ok(()),
            Some(media) => media.tx.try_send(data),
        };
        match outcome {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                state.stop_session(session_id, StopReason::Overflow, &self.logger);
                Err(ErrorCode::Overflow)
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                let reason = if target_role == Role::Device {
                    StopReason::DeviceDisconnected
                } else {
                    StopReason::ClientDisconnected
                };
                state.stop_session(session_id, reason, &self.logger);
                Err(ErrorCode::UnknownSession)
            }
        }
    }

    fn expire(&self, now: Instant) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let pending_ids: Vec<_> = state
            .pending
            .iter()
            .filter(|(_, pending)| now >= pending.deadline)
            .map(|(id, _)| id.clone())
            .collect();
        for id in pending_ids {
            if let Some(pending) = state.pending.remove(&id) {
                let message = ServerMessage::SessionExpired {
                    v: PROTOCOL_VERSION,
                    request_id: pending.request_id,
                    authorization_id: pending.authorization_id,
                };
                state.notify(&pending.client_id, message.clone());
                state.notify(&pending.device_id, message);
                let _ = self.logger.record(Event::SessionDenied);
            }
        }
        let session_ids: Vec<_> = state
            .sessions
            .iter()
            .filter(|(_, session)| now >= session.deadline)
            .map(|(id, _)| id.clone())
            .collect();
        for id in session_ids {
            state.stop_session(&id, StopReason::Expired, &self.logger);
        }
    }

    fn apply_security(&self, security: Arc<Security>) {
        let Ok(mut state) = self.state.lock() else {
            self.security_tx.send_replace(security);
            return;
        };
        // Publish while holding the state lock so a racing connection cannot
        // register using the old snapshot after this reload has swept peers.
        self.security_tx.send_replace(security.clone());
        let stale: Vec<String> = state
            .peers
            .iter()
            .filter(|(_, peer)| !security.policy.allows_pin(&peer.principal, &peer.leaf))
            .map(|(id, _)| id.clone())
            .collect();
        for id in &stale {
            state.peers.remove(id);
            state.devices.remove(id);
        }
        let pending_ids: Vec<_> = state
            .pending
            .iter()
            .filter(|(_, pending)| {
                stale.contains(&pending.client_id)
                    || stale.contains(&pending.device_id)
                    || !security
                        .policy
                        .permits(&pending.client_id, &pending.device_id)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in pending_ids {
            if let Some(pending) = state.pending.remove(&id) {
                if !stale.contains(&pending.device_id) {
                    state.notify(
                        &pending.device_id,
                        ServerMessage::SessionExpired {
                            v: PROTOCOL_VERSION,
                            request_id: pending.request_id.clone(),
                            authorization_id: pending.authorization_id.clone(),
                        },
                    );
                }
                if stale.contains(&pending.client_id) {
                    continue;
                }
                state.notify(
                    &pending.client_id,
                    ServerMessage::Error {
                        v: PROTOCOL_VERSION,
                        code: ErrorCode::Forbidden,
                        request_id: Some(pending.request_id),
                    },
                );
            }
        }
        let session_ids: Vec<_> = state
            .sessions
            .iter()
            .filter(|(_, session)| {
                let revoked_control =
                    stale.contains(&session.client_id) || stale.contains(&session.device_id);
                let revoked_media = [&session.client_media, &session.device_media]
                    .into_iter()
                    .flatten()
                    .any(|media| !security.policy.allows_pin(&media.principal, &media.leaf));
                revoked_control
                    || revoked_media
                    || !security
                        .policy
                        .permits(&session.client_id, &session.device_id)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in session_ids {
            state.stop_session(&id, StopReason::Revoked, &self.logger);
        }
        drop(state);
        self.record(Event::ConfigReloaded);
    }
}

fn random_hex(bytes: usize) -> Result<String, getrandom::Error> {
    let mut output = vec![0u8; bytes];
    getrandom::fill(&mut output)?;
    Ok(hex::encode(output))
}

fn parse_route(uri: &Uri) -> Option<Route> {
    match (uri.path(), uri.query()) {
        ("/v1/control", None) => Some(Route::Control),
        ("/v1/media", Some(query)) => {
            let session_id = query.strip_prefix("session=")?;
            if is_hex(session_id, 64) {
                Some(Route::Media {
                    session_id: session_id.to_owned(),
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .read_buffer_size(16 * 1024)
        .write_buffer_size(16 * 1024)
        .max_write_buffer_size(MAX_MEDIA_BYTES + 64 * 1024)
        .max_message_size(Some(MAX_MEDIA_BYTES))
        .max_frame_size(Some(MAX_MEDIA_BYTES))
        .accept_unmasked_frames(false)
}

async fn send_text<S>(sink: &mut S, message: &ServerMessage) -> bool
where
    S: futures_util::Sink<Message> + Unpin,
{
    let json = message.to_json();
    if json.len() > MAX_CONTROL_BYTES {
        return false;
    }
    time::timeout(SEND_TIMEOUT, sink.send(Message::Text(json.into())))
        .await
        .is_ok_and(|result| result.is_ok())
}

async fn send_binary<S>(sink: &mut S, data: Vec<u8>) -> bool
where
    S: futures_util::Sink<Message> + Unpin,
{
    time::timeout(SEND_TIMEOUT, sink.send(Message::Binary(data.into())))
        .await
        .is_ok_and(|result| result.is_ok())
}

fn error_message(code: ErrorCode, request_id: Option<String>) -> ServerMessage {
    ServerMessage::Error {
        v: PROTOCOL_VERSION,
        code,
        request_id,
    }
}

async fn handle_control(
    ws: WebSocketStream<TlsStream<TcpStream>>,
    principal: Principal,
    leaf: Arc<Vec<u8>>,
    runtime: Runtime,
) {
    let (tx, mut rx) = mpsc::channel(CONTROL_OUTBOX);
    let connection_id = match runtime.register_control(principal.clone(), leaf.clone(), tx.clone())
    {
        Ok(id) => id,
        Err(code) => {
            let (mut sink, _) = ws.split();
            let _ = send_text(&mut sink, &error_message(code, None)).await;
            return;
        }
    };
    let mut security_rx = runtime.security_tx.subscribe();
    // Subscribe before this recheck. If a reload landed between registration
    // and subscribe, the peer is already gone/changed and this closes it; if
    // it lands after the check, the watch branch below closes it.
    if !runtime.connection_is_current(&principal, &leaf, &connection_id) {
        runtime.unregister_control(&principal.id, &connection_id, principal.role.clone());
        return;
    }
    let (mut sink, mut incoming) = ws.split();
    let mut initialized = false;
    // A reboot can lose the TCP FIN. Probe idle devices independently of
    // duplicate logins, which must never be able to evict a healthy peer.
    let mut last_rx = Instant::now();
    let mut probe = time::interval(Duration::from_secs(15));
    probe.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = security_rx.changed() => {
                let security = security_rx.borrow_and_update().clone();
                if !security.policy.allows_pin(&principal, &leaf) {
                    break;
                }
            }
            _ = probe.tick(), if principal.role == Role::Device => {
                let idle = last_rx.elapsed();
                if idle >= Duration::from_secs(45) {
                    break;
                }
                if idle >= Duration::from_secs(15)
                    && !matches!(time::timeout(SEND_TIMEOUT, sink.send(Message::Ping(
                        b"afds-probe".to_vec().into()
                    ))).await, Ok(Ok(()))) {
                    break;
                }
            }
            outgoing = rx.recv() => {
                let Some(outgoing) = outgoing else { break; };
                if !send_text(&mut sink, &outgoing).await {
                    break;
                }
            }
            incoming_message = incoming.next() => {
                let Some(incoming_message) = incoming_message else { break; };
                let Ok(message) = incoming_message else { break; };
                last_rx = Instant::now();
                match message {
                    Message::Text(text) => {
                        let parsed = ClientMessage::from_json(text.as_str());
                        let parsed = match parsed {
                            Ok(parsed) => parsed,
                            Err(error) => {
                                let code = if error == afds_protocol::ProtocolError::UnsupportedVersion {
                                    ErrorCode::UnsupportedVersion
                                } else {
                                    ErrorCode::InvalidRequest
                                };
                                let _ = send_text(&mut sink, &error_message(code, None)).await;
                                break;
                            }
                        };
                        if !initialized {
                            match parsed {
                                ClientMessage::Hello { .. } => {
                                    initialized = true;
                                    let welcome = ServerMessage::Welcome {
                                        v: PROTOCOL_VERSION,
                                        protocol_version: PROTOCOL_VERSION,
                                        connection_id: connection_id.clone(),
                                        identity: principal.id.clone(),
                                        role: principal.role.clone(),
                                    };
                                    if !send_text(&mut sink, &welcome).await {
                                        break;
                                    }
                                }
                                _ => {
                                    let _ = send_text(&mut sink, &error_message(ErrorCode::NotInitialized, None)).await;
                                    break;
                                }
                            }
                            continue;
                        }
                        let request_id = match &parsed {
                            ClientMessage::DeviceStatus { request_id, .. }
                            | ClientMessage::SessionRequest { request_id, .. } => Some(request_id.clone()),
                            _ => None,
                        };
                        if let Err(code) =
                            runtime.handle_control(&principal, &connection_id, parsed)
                        {
                            let fatal = matches!(
                                &code,
                                ErrorCode::AlreadyInitialized
                                    | ErrorCode::UnsupportedVersion
                                    | ErrorCode::NotInitialized
                            );
                            if !send_text(&mut sink, &error_message(code, request_id)).await {
                                break;
                            }
                            if fatal {
                                break;
                            }
                            if !runtime.connection_is_current(
                                &principal,
                                &leaf,
                                &connection_id,
                            ) {
                                break;
                            }
                        }
                    }
                    Message::Binary(_) => {
                        let _ = send_text(&mut sink, &error_message(ErrorCode::InvalidRequest, None)).await;
                        break;
                    }
                    Message::Ping(payload) => {
                        if time::timeout(SEND_TIMEOUT, sink.send(Message::Pong(payload))).await.is_err() {
                            break;
                        }
                    }
                    Message::Pong(_) | Message::Frame(_) => {}
                    Message::Close(_) => break,
                }
            }
        }
    }
    runtime.unregister_control(&principal.id, &connection_id, principal.role.clone());
}

async fn handle_media(
    ws: WebSocketStream<TlsStream<TcpStream>>,
    session_id: String,
    principal: Principal,
    leaf: Arc<Vec<u8>>,
    runtime: Runtime,
) {
    let (mut sink, mut incoming) = ws.split();
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(MEDIA_QUEUE);
    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    let media_id = match runtime.attach_media(&session_id, &principal, leaf.clone(), tx, cancel_tx)
    {
        Ok(media_id) => media_id,
        Err(code) => {
            let _ = code;
            let _ = sink.send(Message::Close(None)).await;
            return;
        }
    };
    if *cancel_rx.borrow() {
        runtime.detach_media(&session_id, &principal, &media_id);
        let _ = sink.send(Message::Close(None)).await;
        return;
    }
    let mut security_rx = runtime.security_tx.subscribe();
    loop {
        tokio::select! {
            biased;
            _ = security_rx.changed() => {
                let security = security_rx.borrow_and_update().clone();
                if !security.policy.allows_pin(&principal, &leaf) {
                    break;
                }
            }
            // A dedicated watch signal beats a full data queue; it is never
            // dropped merely because backpressure triggered the stop.
            _ = cancel_rx.changed() => break,
            command = rx.recv() => {
                match command {
                    Some(data) => {
                        if !send_binary(&mut sink, data).await { break; }
                    }
                    None => break,
                }
            }
            incoming_message = incoming.next() => {
                let Some(Ok(message)) = incoming_message else { break; };
                match message {
                    Message::Binary(data) => {
                        if runtime.relay(&session_id, &principal, &media_id, data.to_vec()).is_err() {
                            break;
                        }
                    }
                    Message::Ping(payload) => {
                        if time::timeout(SEND_TIMEOUT, sink.send(Message::Pong(payload))).await.is_err() {
                            break;
                        }
                    }
                    Message::Pong(_) | Message::Frame(_) => {}
                    Message::Text(_) | Message::Close(_) => break,
                }
            }
        }
    }
    runtime.detach_media(&session_id, &principal, &media_id);
    let _ = time::timeout(SEND_TIMEOUT / 4, sink.close()).await;
}

async fn handle_connection(stream: TcpStream, runtime: Runtime) {
    let security = runtime.security();
    let acceptor = TlsAcceptor::from(security.tls.clone());
    let Ok(Ok(tls)) = time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await else {
        runtime.record(Event::AuthRejected);
        return;
    };
    let Some(leaf) = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|chain| chain.first())
        .map(|leaf| leaf.as_ref().to_vec())
    else {
        runtime.record(Event::AuthRejected);
        return;
    };
    let Some(principal) = security.policy.principal_for_leaf(&leaf).cloned() else {
        runtime.record(Event::AuthRejected);
        return;
    };
    let leaf = Arc::new(leaf);

    let route_slot = Arc::new(Mutex::new(None::<Route>));
    let slot = route_slot.clone();
    let callback = move |request: &Request,
                         response: Response|
          -> Result<Response, ErrorResponse> {
        let Some(route) = parse_route(request.uri()) else {
            let mut rejection =
                tokio_tungstenite::tungstenite::http::Response::new(Some("not found".to_owned()));
            *rejection.status_mut() = StatusCode::NOT_FOUND;
            return Err(rejection);
        };
        if let Ok(mut slot) = slot.lock() {
            *slot = Some(route);
        }
        Ok(response)
    };
    let Ok(Ok(ws)) = time::timeout(
        HANDSHAKE_TIMEOUT,
        accept_hdr_async_with_config(tls, callback, Some(ws_config())),
    )
    .await
    else {
        return;
    };
    let route = route_slot.lock().ok().and_then(|mut slot| slot.take());
    match route {
        Some(Route::Control) => handle_control(ws, principal, leaf, runtime).await,
        Some(Route::Media { session_id }) => {
            handle_media(ws, session_id, principal, leaf, runtime).await
        }
        None => {}
    }
}

async fn bind_health(runtime_dir: &Path) -> Results<(PathBuf, UnixListener)> {
    if !runtime_dir.is_absolute() {
        return Err("runtime directory must be absolute".into());
    }
    if !runtime_dir.exists() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(runtime_dir)?;
    }
    let metadata = fs::symlink_metadata(runtime_dir)?;
    if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
        return Err("invalid runtime directory".into());
    }
    fs::set_permissions(runtime_dir, fs::Permissions::from_mode(0o700))?;
    let path = runtime_dir.join(HEALTH_SOCKET);
    if let Ok(metadata) = fs::symlink_metadata(&path) {
        use std::os::unix::fs::FileTypeExt;
        if !metadata.file_type().is_socket() {
            return Err("runtime path exists and is not a socket".into());
        }
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    Ok((path, listener))
}

async fn serve_health(listener: UnixListener) {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        tokio::spawn(async move {
            let mut scratch = [0u8; 32];
            let _ = time::timeout(Duration::from_millis(250), stream.read(&mut scratch)).await;
            let body = format!(
                "{{\"status\":\"ok\",\"service\":\"afds-nas\",\"version\":\"{}\"}}\n",
                env!("CARGO_PKG_VERSION")
            );
            let _ = time::timeout(
                Duration::from_millis(250),
                stream.write_all(body.as_bytes()),
            )
            .await;
        });
    }
}

/// Blocking client used only by the container health check.
pub fn healthcheck(socket_path: &Path) -> Results<()> {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixStream as StdUnixStream,
    };
    let mut stream = StdUnixStream::connect(socket_path)?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    stream.write_all(b"health\n")?;
    let mut response = String::new();
    stream.take(512).read_to_string(&mut response)?;
    if response.starts_with("{\"status\":\"ok\",\"service\":\"afds-nas\",") {
        Ok(())
    } else {
        Err("health response rejected".into())
    }
}

async fn reload_config(
    config_path: PathBuf,
    original_listen: std::net::SocketAddr,
    original_log_dir: PathBuf,
    tx: mpsc::Sender<Arc<Security>>,
    logger: Arc<Logger>,
) {
    let mut signal = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()) {
        Ok(signal) => signal,
        Err(_) => return,
    };
    while signal.recv().await.is_some() {
        let candidate = Config::load(&config_path).and_then(|loaded| {
            if loaded.listen != original_listen || loaded.raw.log_directory != original_log_dir {
                return Err("reload cannot change listener or log directory".into());
            }
            Ok(loaded.raw)
        });
        let next = match candidate {
            Ok(raw) => Security::load(&raw).map(Arc::new),
            Err(error) => Err(error),
        };
        match next {
            Ok(security) if tx.try_send(security.clone()).is_ok() => {}
            _ => {
                let _ = logger.record(Event::ConfigReloadRejected);
            }
        }
    }
}

async fn shutdown_signal() {
    let mut term = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        Ok(signal) => signal,
        Err(_) => return,
    };
    let mut int = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()) {
        Ok(signal) => signal,
        Err(_) => return,
    };
    tokio::select! {
        _ = term.recv() => {}
        _ = int.recv() => {}
    }
}

fn managed_security(base: &Arc<Security>, path: Option<&Path>) -> Arc<Security> {
    let Some(path) = path else {
        return base.clone();
    };
    // Missing, conflicting or corrupt ledger revokes managed access only.
    match crate::registry::Registry::load(path).and_then(|r| base.policy.with_registry(&r)) {
        Ok(policy) => Arc::new(Security {
            tls: base.tls.clone(),
            policy: Arc::new(policy),
        }),
        Err(_) => base.clone(),
    }
}

pub async fn run(config_path: PathBuf, runtime_dir: PathBuf) -> Results<()> {
    let loaded = Config::load(&config_path)?;
    let original_listen = loaded.listen;
    let original_log_dir = loaded.raw.log_directory.clone();
    let mut base = Arc::new(Security::load(&loaded.raw)?);
    let registry = std::env::var_os("AFDS_REGISTRY").map(PathBuf::from);
    let security = managed_security(&base, registry.as_deref());
    let mut refresh = time::interval(Duration::from_secs(1));
    let logger = Arc::new(Logger::open(&loaded.raw.log_directory)?);
    let runtime = Runtime::new(logger.clone(), security.clone());
    let _ = logger.record(Event::ServiceStarted);

    let listener = TcpListener::bind(original_listen).await?;
    let handshake_permits = Arc::new(Semaphore::new(MAX_PENDING_HANDSHAKES));
    let (health_path, health_listener) = bind_health(&runtime_dir).await?;
    let health_task = tokio::spawn(serve_health(health_listener));
    let _ = logger.record(Event::ListenerReady);

    let (reload_tx, mut reload_rx) = mpsc::channel::<Arc<Security>>(4);
    let reload_task = tokio::spawn(reload_config(
        config_path,
        original_listen,
        original_log_dir,
        reload_tx,
        logger.clone(),
    ));

    let mut tick = time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut shutdown = Box::pin(shutdown_signal());
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let Ok(permit) = handshake_permits.clone().try_acquire_owned() else {
                            drop(stream);
                            continue;
                        };
                        let runtime = runtime.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            handle_connection(stream, runtime).await;
                        });
                    }
                    Err(_) => {
                        let _ = logger.record(Event::ServiceStopping);
                        break;
                    }
                }
            }
            changed = reload_rx.recv() => {
                if let Some(security) = changed {
                    base = security;
                    runtime.apply_security(managed_security(&base, registry.as_deref()));
                }
            }
            _ = refresh.tick(), if registry.is_some() => {
                let next = managed_security(&base, registry.as_deref());
                if runtime.security().policy != next.policy { runtime.apply_security(next); }
            }
            _ = tick.tick() => runtime.expire(Instant::now()),
            _ = &mut shutdown => break,
        }
    }
    let _ = logger.record(Event::ServiceStopping);
    reload_task.abort();
    health_task.abort();
    let _ = fs::remove_file(&health_path);
    let _ = fs::remove_dir(&runtime_dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stop_cancellation_survives_a_full_media_data_queue() {
        let temp = tempfile::tempdir().unwrap();
        let logger = Logger::open(temp.path()).unwrap();
        let (tx, mut rx) = mpsc::channel(1);
        tx.try_send(vec![7u8]).unwrap();
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let principal = Principal {
            id: "client-sim-01".into(),
            role: Role::Client,
        };
        let mut state = State::default();
        state.sessions.insert(
            "session".into(),
            Session {
                id: "session".into(),
                client_id: principal.id.clone(),
                device_id: "device-sim-01".into(),
                deadline: Instant::now() + Duration::from_secs(120),
                client_media: Some(MediaBinding {
                    media_id: "media".into(),
                    principal,
                    leaf: Arc::new(vec![1, 2, 3]),
                    tx,
                    cancel: cancel_tx,
                }),
                device_media: None,
            },
        );
        assert!(state.stop_session("session", StopReason::Overflow, &logger));
        assert!(*cancel_rx.borrow());
        // Both the dedicated cancellation and sender closure are observable
        // even though the bounded data queue is full and still holds one item.
        assert!(cancel_rx.changed().await.is_ok());
        assert_eq!(rx.try_recv().unwrap(), vec![7u8]);
        assert!(matches!(
            rx.try_recv(),
            Err(mpsc::error::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn control_state_operations_require_the_registered_connection_id() {
        let principal = Principal {
            id: "client-sim-01".into(),
            role: Role::Client,
        };
        let (tx, _rx) = mpsc::channel(1);
        let mut state = State::default();
        state.peers.insert(
            principal.id.clone(),
            Peer {
                connection_id: "current-connection".into(),
                principal: principal.clone(),
                leaf: Arc::new(vec![4, 5, 6]),
                tx,
            },
        );
        assert!(state.control_matches(&principal, "current-connection"));
        // A revoked handler or a second handler retaining the same principal
        // cannot act on the state slot of the current connection.
        assert!(!state.control_matches(&principal, "stale-connection"));
        assert!(!state.control_matches(&principal, ""));
    }
}
