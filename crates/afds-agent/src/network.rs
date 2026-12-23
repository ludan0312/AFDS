//! P1-E2a outbound-only phone link for the local synthetic relay.
//!
//! Enabled only in the Android build feature `network`. The owner starts it
//! explicitly from the module WebUI. It never opens a listening network port,
//! never captures screen/video and never injects input. The only data it sends
//! after local approval is an echo of opaque synthetic relay frames received
//! back from the authorized client on the bound media connection.

use afds_protocol::{
    Capability, ClientMessage, ErrorCode, MAX_CONTROL_BYTES, MAX_MEDIA_BYTES, PROTOCOL_VERSION,
    Role, Scope, ServerMessage,
};
use futures_util::{SinkExt, StreamExt};
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
};
use serde::Deserialize;
use std::{
    error::Error,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tokio::{
    net::TcpStream,
    sync::{mpsc, watch},
    time::timeout,
};
use tokio_rustls::{TlsConnector, client::TlsStream};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig},
};

type BoxError = Box<dyn Error + Send + Sync>;
type Result<T> = std::result::Result<T, BoxError>;
type Ws = WebSocketStream<TlsStream<TcpStream>>;

const CONFIG_SCHEMA_VERSION: u16 = 1;
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(10);
const AUTHORIZATION_BYTES: usize = 32;
const SESSION_BYTES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
enum LinkState {
    Stopped,
    Connecting,
    Reconnecting {
        attempt: u32,
        delay_ms: u64,
    },
    Online,
    Pending {
        authorization_id: String,
        decision_sent: bool,
    },
    Active {
        session_id: String,
    },
    Stopping {
        session_id: String,
    },
    Error,
}

impl LinkState {
    fn text(&self) -> String {
        match self {
            Self::Stopped => "net-stopped".into(),
            Self::Connecting => "net-connecting".into(),
            Self::Reconnecting { attempt, delay_ms } => {
                format!("net-reconnecting:{attempt}:{delay_ms}")
            }
            Self::Online => "net-online".into(),
            Self::Pending {
                authorization_id,
                decision_sent: false,
            } => format!("net-pending:{authorization_id}"),
            Self::Pending {
                authorization_id,
                decision_sent: true,
            } => format!("net-approving:{authorization_id}"),
            Self::Active { session_id } => format!("net-active:{session_id}"),
            Self::Stopping { session_id } => format!("net-stopping:{session_id}"),
            Self::Error => "net-error".into(),
        }
    }
}

type SharedState = Arc<Mutex<LinkState>>;

fn set_state(state: &SharedState, next: LinkState) {
    if let Ok(mut value) = state.lock() {
        *value = next;
    }
}

fn get_state(state: &SharedState) -> LinkState {
    state
        .lock()
        .map(|value| value.clone())
        .unwrap_or(LinkState::Error)
}

#[derive(Debug)]
enum Command {
    Allow(String),
    Deny(String),
    StopSession,
    Shutdown,
}

/// The local root service owns this handle. Dropping the service signals the
/// network worker to close its outbound connection.
pub struct Controller {
    state: SharedState,
    tx: Option<mpsc::UnboundedSender<Command>>,
    handle: Option<thread::JoinHandle<()>>,
    automatic: bool,
}

impl Controller {
    pub fn start(network_dir: PathBuf) -> Self {
        let automatic = load_config(&network_dir).is_ok_and(|config| config.auto_connect);
        let state: SharedState = Arc::new(Mutex::new(LinkState::Connecting));
        let (tx, rx) = mpsc::unbounded_channel();
        let worker_state = state.clone();
        let spawned = thread::Builder::new()
            .name("afds-net".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| -> BoxError { Box::new(error) })
                    .and_then(|runtime| runtime.block_on(worker(network_dir, &worker_state, rx)));
                if let Err(error) = result {
                    eprintln!("AFDS network link stopped: {error}");
                    set_state(&worker_state, LinkState::Error);
                }
            });
        match spawned {
            Ok(handle) => Self {
                state,
                tx: Some(tx),
                handle: Some(handle),
                automatic,
            },
            Err(_) => {
                set_state(&state, LinkState::Error);
                Self {
                    state,
                    tx: None,
                    handle: None,
                    automatic,
                }
            }
        }
    }

    pub fn status(&self) -> String {
        get_state(&self.state).text()
    }

    pub fn is_automatic(&self) -> bool {
        self.automatic
    }

    fn finished(&self) -> bool {
        self.handle
            .as_ref()
            .is_none_or(std::thread::JoinHandle::is_finished)
    }

    fn send(&self, command: Command) -> bool {
        self.tx
            .as_ref()
            .is_some_and(|sender| sender.send(command).is_ok())
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        if let Some(sender) = self.tx.take() {
            let _ = sender.send(Command::Shutdown);
        }
        // Do not join here: the local service can stop while the worker is in
        // a blocking TLS/DNS step. The process exits immediately afterwards;
        // in a long-lived process the worker still observes Shutdown.
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    schema_version: u16,
    identity: String,
    host: String,
    port: u16,
    server_name: String,
    #[serde(default)]
    auto_connect: bool,
    #[serde(default)]
    auto_approve_synthetic: bool,
    #[serde(default = "default_server_ca")]
    server_ca: PathBuf,
    #[serde(default = "default_client_certificate")]
    client_certificate: PathBuf,
    #[serde(default = "default_client_private_key")]
    client_private_key: PathBuf,
    #[serde(default = "default_heartbeat_interval_ms")]
    heartbeat_interval_ms: u64,
    #[serde(default)]
    reconnect: ReconnectConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconnectConfig {
    #[serde(default)]
    enabled: bool,
    #[serde(default = "default_reconnect_initial_ms")]
    initial_delay_ms: u64,
    #[serde(default = "default_reconnect_max_ms")]
    max_delay_ms: u64,
    /// Zero means unlimited consecutive attempts; the delay is capped by
    /// `max_delay_ms` and every successful connect resets the attempt count.
    #[serde(default)]
    max_attempts: u32,
}

impl Default for ReconnectConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            initial_delay_ms: default_reconnect_initial_ms(),
            max_delay_ms: default_reconnect_max_ms(),
            max_attempts: 0,
        }
    }
}

fn default_server_ca() -> PathBuf {
    PathBuf::from("server-ca.pem")
}

fn default_client_certificate() -> PathBuf {
    PathBuf::from("device-chain.pem")
}

fn default_client_private_key() -> PathBuf {
    PathBuf::from("device-key.pem")
}

fn default_heartbeat_interval_ms() -> u64 {
    15_000
}

fn default_reconnect_initial_ms() -> u64 {
    1_000
}

fn default_reconnect_max_ms() -> u64 {
    30_000
}

/// Boot-time opt-in for the owner-approved final phone mode. Absent/false
/// keeps the original manual start + per-request approval behavior.
pub fn auto_connect_requested(network_dir: &Path) -> bool {
    load_config(network_dir).is_ok_and(|config| config.auto_connect)
}

fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    use std::io::Read;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    Ok(bytes)
}

fn verify_private_file(path: &Path) -> io::Result<()> {
    crate::local::verify(path, 0o100600)
}

fn load_config(network_dir: &Path) -> Result<Config> {
    crate::local::verify(network_dir, 0o40700)?;
    let path = network_dir.join("config.json");
    verify_private_file(&path)?;
    let config: Config = serde_json::from_slice(&read_file(&path)?)?;
    if config.schema_version != CONFIG_SCHEMA_VERSION
        || config.port == 0
        || afds_protocol::validate_identity(&config.identity).is_err()
        || !valid_hostname(&config.host)
        || !valid_server_name(&config.server_name)
        || !(100..=300_000).contains(&config.heartbeat_interval_ms)
        || !(50..=300_000).contains(&config.reconnect.initial_delay_ms)
        || config.reconnect.max_delay_ms < config.reconnect.initial_delay_ms
        || config.reconnect.max_delay_ms > 300_000
        || config.reconnect.max_attempts > 10_000
    {
        return Err(io::Error::from(io::ErrorKind::InvalidData).into());
    }
    for path in [
        &config.server_ca,
        &config.client_certificate,
        &config.client_private_key,
    ] {
        verify_private_file(&resolve_asset(network_dir, path)?)?;
    }
    Ok(config)
}

/// Relative asset paths must be a single file name inside the root-owned
/// network directory. Absolute paths are accepted for deployments that keep
/// the private files elsewhere; every resolved file is still checked for
/// root:root, 0600, regular-file, and non-symlink metadata.
fn resolve_asset(network_dir: &Path, configured: &Path) -> Result<PathBuf> {
    if configured.is_absolute() {
        return Ok(configured.to_path_buf());
    }
    let mut components = configured.components();
    match (components.next(), components.next()) {
        (Some(std::path::Component::Normal(name)), None) => Ok(network_dir.join(name)),
        _ => Err(io::Error::from(io::ErrorKind::InvalidInput).into()),
    }
}

fn valid_hostname(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && value
            .as_bytes()
            .last()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
}

fn valid_server_name(value: &str) -> bool {
    valid_hostname(value) || value.parse::<std::net::Ipv4Addr>().is_ok()
}

#[allow(deprecated)]
fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn load_tls(network_dir: &Path, config: &Config) -> Result<Arc<ClientConfig>> {
    let ca_bytes = read_file(&resolve_asset(network_dir, &config.server_ca)?)?;
    let mut roots = RootCertStore::empty();
    let mut ca_count = 0usize;
    for cert in CertificateDer::pem_slice_iter(&ca_bytes) {
        roots.add(cert?)?;
        ca_count += 1;
    }
    if ca_count == 0 {
        return Err(io::Error::from(io::ErrorKind::InvalidData).into());
    }
    let chain_bytes = read_file(&resolve_asset(network_dir, &config.client_certificate)?)?;
    let chain =
        CertificateDer::pem_slice_iter(&chain_bytes).collect::<std::result::Result<Vec<_>, _>>()?;
    if chain.is_empty() {
        return Err(io::Error::from(io::ErrorKind::InvalidData).into());
    }
    let key_bytes = read_file(&resolve_asset(network_dir, &config.client_private_key)?)?;
    let key = PrivateKeyDer::from_pem_slice(&key_bytes)?;
    let mut config = ClientConfig::builder_with_provider(crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots)
        .with_client_auth_cert(chain, key)?;
    config.enable_early_data = false;
    Ok(Arc::new(config))
}

fn websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .read_buffer_size(16 * 1024)
        .write_buffer_size(16 * 1024)
        .max_write_buffer_size(MAX_MEDIA_BYTES + 64 * 1024)
        .max_message_size(Some(MAX_MEDIA_BYTES))
        .max_frame_size(Some(MAX_MEDIA_BYTES))
        .accept_unmasked_frames(false)
}

async fn connect_ws(tls: &Arc<ClientConfig>, config: &Config, path: &str) -> Result<Ws> {
    let tcp = timeout(
        IO_TIMEOUT,
        TcpStream::connect((config.host.as_str(), config.port)),
    )
    .await??;
    let server_name = ServerName::try_from(config.server_name.clone())?;
    let tls_stream = timeout(
        IO_TIMEOUT,
        TlsConnector::from(tls.clone()).connect(server_name, tcp),
    )
    .await??;
    let request = format!("wss://{}:{}{}", config.host, config.port, path).into_client_request()?;
    let (ws, _) = timeout(
        IO_TIMEOUT,
        tokio_tungstenite::client_async_with_config(request, tls_stream, Some(websocket_config())),
    )
    .await??;
    Ok(ws)
}

async fn open_control(tls: &Arc<ClientConfig>, config: &Config) -> Result<Ws> {
    let mut ws = connect_ws(tls, config, "/v1/control").await?;
    ws.send(Message::Text(
        ClientMessage::Hello {
            v: PROTOCOL_VERSION,
        }
        .to_json()
        .into(),
    ))
    .await?;
    let expected_identity = &config.identity;
    loop {
        let incoming = timeout(IO_TIMEOUT, ws.next()).await?;
        let Some(message) = incoming else {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "control ended").into());
        };
        let message = message?;
        match message {
            Message::Text(text) => {
                if text.len() > MAX_CONTROL_BYTES {
                    return Err(io::Error::from(io::ErrorKind::InvalidData).into());
                }
                match ServerMessage::from_json(text.as_str())? {
                    ServerMessage::Welcome {
                        protocol_version,
                        identity,
                        role,
                        ..
                    } if protocol_version == PROTOCOL_VERSION
                        && role == Role::Device
                        && &identity == expected_identity =>
                    {
                        return Ok(ws);
                    }
                    _ => return Err(io::Error::from(io::ErrorKind::PermissionDenied).into()),
                }
            }
            Message::Ping(payload) => {
                ws.send(Message::Pong(payload)).await?;
            }
            Message::Pong(_) | Message::Frame(_) => {}
            _ => return Err(io::Error::from(io::ErrorKind::InvalidData).into()),
        }
    }
}

fn is_lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

async fn echo_media(ws: Ws, mut stop: watch::Receiver<bool>) {
    let (mut sink, mut stream) = ws.split();
    loop {
        tokio::select! {
            _ = stop.changed() => break,
            message = stream.next() => {
                let Some(Ok(message)) = message else { break; };
                match message {
                    Message::Binary(data) => {
                        if sink.send(Message::Binary(data)).await.is_err() { break; }
                    }
                    Message::Ping(data) => {
                        if sink.send(Message::Pong(data)).await.is_err() { break; }
                    }
                    Message::Pong(_) | Message::Frame(_) => {}
                    Message::Close(_) | Message::Text(_) => break,
                }
            }
        }
    }
}

fn send_client<S>(
    sink: &mut S,
    message: ClientMessage,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>>
where
    S: futures_util::Sink<Message> + Unpin + Send,
    S::Error: std::error::Error + Send + Sync + 'static,
{
    Box::pin(async move {
        sink.send(Message::Text(message.to_json().into()))
            .await
            .map_err(|error| -> BoxError { Box::new(error) })
    })
}

async fn run_connection(
    config: &Config,
    tls: &Arc<ClientConfig>,
    state: &SharedState,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    connected: &mut bool,
) -> Result<()> {
    let control = open_control(tls, config).await?;
    let (mut sink, mut stream) = control.split();
    sink.send(Message::Text(
        ClientMessage::DeviceReady {
            v: PROTOCOL_VERSION,
            capabilities: vec![Capability::SyntheticRelay],
        }
        .to_json()
        .into(),
    ))
    .await?;
    set_state(state, LinkState::Online);
    *connected = true;

    let mut pending: Option<(String, bool)> = None;
    let mut active: Option<(String, watch::Sender<bool>)> = None;
    let mut heartbeat = tokio::time::interval(Duration::from_millis(config.heartbeat_interval_ms));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    heartbeat.tick().await;
    let mut awaiting_pong = false;
    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                if awaiting_pong {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "heartbeat timeout").into());
                }
                sink.send(Message::Ping(b"afds-heartbeat".to_vec().into())).await?;
                awaiting_pong = true;
            }
            incoming = stream.next() => {
                let Some(incoming) = incoming else {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "control ended").into());
                };
                match incoming? {
                    Message::Text(text) => {
                        if text.len() > MAX_CONTROL_BYTES {
                            return Err(io::Error::from(io::ErrorKind::InvalidData).into());
                        }
                        match ServerMessage::from_json(text.as_str())? {
                            ServerMessage::SessionRequested {
                                authorization_id,
                                scopes,
                                ..
                            } => {
                                if !is_lower_hex(&authorization_id, AUTHORIZATION_BYTES)
                                    || scopes != [Scope::SyntheticRelay]
                                {
                                    return Err(io::Error::from(io::ErrorKind::InvalidData).into());
                                }
                                if pending.is_none() && active.is_none() {
                                    let automatic = config.auto_approve_synthetic;
                                    pending =
                                        Some((authorization_id.clone(), automatic));
                                    set_state(
                                        state,
                                        LinkState::Pending {
                                            authorization_id: authorization_id.clone(),
                                            decision_sent: automatic,
                                        },
                                    );
                                    if automatic {
                                        send_client(
                                            &mut sink,
                                            ClientMessage::SessionDecide {
                                                v: PROTOCOL_VERSION,
                                                authorization_id,
                                                decision: afds_protocol::Decision::Approve,
                                            },
                                        )
                                        .await?;
                                    }
                                } else {
                                    send_client(
                                        &mut sink,
                                        ClientMessage::SessionDecide {
                                            v: PROTOCOL_VERSION,
                                            authorization_id,
                                            decision: afds_protocol::Decision::Deny,
                                        },
                                    )
                                    .await?;
                                }
                            }
                            ServerMessage::SessionApproved {
                                authorization_id,
                                session,
                                ..
                            } => {
                                let approved = pending
                                    .as_ref()
                                    .is_some_and(|(current, sent)| {
                                        current == &authorization_id && *sent
                                    });
                                if !approved
                                    || !is_lower_hex(&session.session_id, SESSION_BYTES)
                                {
                                    return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
                                }
                                pending = None;
                                let session_id = session.session_id;
                                let media = connect_ws(
                                    tls,
                                    config,
                                    &format!("/v1/media?session={session_id}"),
                                )
                                .await?;
                                let (stop_tx, stop_rx) = watch::channel(false);
                                tokio::spawn(echo_media(media, stop_rx));
                                active = Some((session_id.clone(), stop_tx));
                                // Publish Active only after the device media
                                // WSS is attached; before this it still reads
                                // as "approved, waiting for NAS confirmation".
                                set_state(
                                    state,
                                    LinkState::Active { session_id },
                                );
                            }
                            ServerMessage::SessionExpired {
                                authorization_id,
                                ..
                            } => {
                                if pending
                                    .as_ref()
                                    .is_some_and(|(current, _)| current == &authorization_id)
                                {
                                    pending = None;
                                    set_state(state, LinkState::Online);
                                }
                            }
                            ServerMessage::SessionStopped { session_id, .. } => {
                                if let Some((current, _)) = active.as_ref()
                                    && current == &session_id
                                    && let Some((_, stop_tx)) = active.take()
                                {
                                    let _ = stop_tx.send(true);
                                    set_state(state, LinkState::Online);
                                }
                            }
                            ServerMessage::Error { code, .. } => match code {
                                ErrorCode::UnknownAuthorization
                                | ErrorCode::Expired
                                | ErrorCode::ConnectionLimit
                                | ErrorCode::DeviceUnavailable
                                | ErrorCode::TooManyPending => {
                                    // A decision can race NAT expiry or capacity checks.
                                    // The pending authorization is gone on the server;
                                    // drop it locally and remain usable. A stale error
                                    // arriving after SessionExpired is idempotent.
                                    pending = None;
                                    if active.is_none() {
                                        set_state(state, LinkState::Online);
                                    }
                                }
                                ErrorCode::UnknownSession => {
                                    if let Some((_, stop_tx)) = active.take() {
                                        let _ = stop_tx.send(true);
                                    }
                                    pending = None;
                                    set_state(state, LinkState::Online);
                                }
                                _ => return Err(io::Error::from(io::ErrorKind::PermissionDenied).into()),
                            },
                            _ => return Err(io::Error::from(io::ErrorKind::InvalidData).into()),
                        }
                    }
                    Message::Ping(payload) => sink.send(Message::Pong(payload)).await?,
                    Message::Pong(_) => { awaiting_pong = false; }
                    Message::Frame(_) => {}
                    Message::Close(_) => {
                        return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "closed").into());
                    }
                    Message::Binary(_) => return Err(io::Error::from(io::ErrorKind::InvalidData).into()),
                }
            }
            command = commands.recv() => {
                match command {
                    Some(Command::Allow(authorization_id)) => {
                        if let Some((current, sent)) = pending.as_mut()
                            && current == &authorization_id
                            && !*sent
                        {
                            send_client(
                                &mut sink,
                                ClientMessage::SessionDecide {
                                    v: PROTOCOL_VERSION,
                                    authorization_id,
                                    decision: afds_protocol::Decision::Approve,
                                },
                            )
                            .await?;
                            *sent = true;
                            set_state(
                                state,
                                LinkState::Pending {
                                    authorization_id: current.clone(),
                                    decision_sent: true,
                                },
                            );
                        }
                    }
                    Some(Command::Deny(authorization_id)) => {
                        let matches = pending
                            .as_ref()
                            .is_some_and(|(current, sent)| current == &authorization_id && !*sent);
                        if matches {
                            send_client(
                                &mut sink,
                                ClientMessage::SessionDecide {
                                    v: PROTOCOL_VERSION,
                                    authorization_id,
                                    decision: afds_protocol::Decision::Deny,
                                },
                            )
                            .await?;
                            pending = None;
                            set_state(state, LinkState::Online);
                        }
                    }
                    Some(Command::StopSession) => {
                        if let Some((session_id, _)) = active.as_ref() {
                            let session_id = session_id.clone();
                            send_client(
                                &mut sink,
                                ClientMessage::SessionStop {
                                    v: PROTOCOL_VERSION,
                                    session_id: session_id.clone(),
                                },
                            )
                            .await?;
                            set_state(state, LinkState::Stopping { session_id });
                        }
                    }
                    Some(Command::Shutdown) | None => {
                        if let Some((_, stop_tx)) = active.take() {
                            let _ = stop_tx.send(true);
                        }
                        set_state(state, LinkState::Stopped);
                        return Ok(());
                    }
                }
            }
        }
    }
}

fn reconnect_delay(strategy: &ReconnectConfig, attempt: u32) -> u64 {
    let exponent = attempt.saturating_sub(1).min(31);
    strategy
        .initial_delay_ms
        .saturating_mul(1u64 << exponent)
        .min(strategy.max_delay_ms)
}

async fn worker(
    network_dir: PathBuf,
    state: &SharedState,
    mut commands: mpsc::UnboundedReceiver<Command>,
) -> Result<()> {
    let config = load_config(&network_dir)?;
    let tls = load_tls(&network_dir, &config)?;
    let mut failures = 0u32;
    loop {
        let mut connected = false;
        match run_connection(&config, &tls, state, &mut commands, &mut connected).await {
            Ok(()) => return Ok(()),
            Err(error) => {
                if !config.reconnect.enabled {
                    return Err(error);
                }
                if connected {
                    failures = 0;
                }
                failures = failures.saturating_add(1);
                if config.reconnect.max_attempts > 0 && failures > config.reconnect.max_attempts {
                    return Err(error);
                }
                let delay_ms = reconnect_delay(&config.reconnect, failures);
                set_state(
                    state,
                    LinkState::Reconnecting {
                        attempt: failures,
                        delay_ms,
                    },
                );
                let sleep = tokio::time::sleep(Duration::from_millis(delay_ms));
                tokio::pin!(sleep);
                loop {
                    tokio::select! {
                        _ = &mut sleep => break,
                        command = commands.recv() => match command {
                            Some(Command::Shutdown) | None => {
                                set_state(state, LinkState::Stopped);
                                return Ok(());
                            }
                            _ => {}
                        },
                    }
                }
            }
        }
    }
}

/// Called by the root-only local control socket.
pub fn command(word: &str, controller: &mut Option<Controller>, network_dir: &Path) -> String {
    if word == "net-status" {
        return controller
            .as_ref()
            .map_or_else(|| "net-stopped".into(), Controller::status);
    }
    if word == "net-start" {
        if let Some(current) = controller.as_ref()
            && !current.finished()
        {
            return current.status();
        }
        *controller = Some(Controller::start(network_dir.to_path_buf()));
        return "accepted".into();
    }
    let Some(current) = controller.as_mut() else {
        return "denied".into();
    };
    if word == "net-stop" {
        return if current.send(Command::Shutdown) {
            "accepted".into()
        } else {
            "denied".into()
        };
    }
    if word == "net-stop-session" {
        let active = matches!(get_state(&current.state), LinkState::Active { .. });
        if !active {
            return "denied".into();
        }
        if current.send(Command::StopSession) {
            if let LinkState::Active { session_id } = get_state(&current.state) {
                set_state(&current.state, LinkState::Stopping { session_id });
            }
            return "accepted".into();
        }
        set_state(&current.state, LinkState::Error);
        return "denied".into();
    }
    if let Some(id) = word.strip_prefix("net-allow-") {
        let pending = matches!(
            get_state(&current.state),
            LinkState::Pending {
                authorization_id,
                decision_sent: false,
            } if authorization_id == id
        );
        if !is_lower_hex(id, AUTHORIZATION_BYTES) || !pending {
            return "denied".into();
        }
        // Mark the decision before queuing it so a second UI/CLI action can
        // never receive "accepted" for a command the worker will ignore.
        set_state(
            &current.state,
            LinkState::Pending {
                authorization_id: id.to_owned(),
                decision_sent: true,
            },
        );
        if current.send(Command::Allow(id.to_owned())) {
            return "accepted".into();
        } else {
            set_state(&current.state, LinkState::Error);
            return "denied".into();
        }
    }
    if let Some(id) = word.strip_prefix("net-deny-") {
        let pending = matches!(
            get_state(&current.state),
            LinkState::Pending {
                authorization_id,
                decision_sent: false,
            } if authorization_id == id
        );
        if !is_lower_hex(id, AUTHORIZATION_BYTES) || !pending {
            return "denied".into();
        }
        // Denial is local until the worker sends it; hide the pending UI now.
        set_state(&current.state, LinkState::Online);
        if current.send(Command::Deny(id.to_owned())) {
            return "accepted".into();
        } else {
            set_state(&current.state, LinkState::Error);
            return "denied".into();
        }
    }
    "denied".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_text_fits_the_local_control_limit() {
        for value in [
            LinkState::Stopped,
            LinkState::Connecting,
            LinkState::Reconnecting {
                attempt: 10,
                delay_ms: 30_000,
            },
            LinkState::Online,
            LinkState::Error,
            LinkState::Pending {
                authorization_id: "a".repeat(32),
                decision_sent: false,
            },
            LinkState::Pending {
                authorization_id: "a".repeat(32),
                decision_sent: true,
            },
            LinkState::Active {
                session_id: "b".repeat(64),
            },
            LinkState::Stopping {
                session_id: "b".repeat(64),
            },
        ] {
            let text = value.text();
            assert!(!text.is_empty() && text.len() < 80);
        }
    }

    #[test]
    fn config_validation_rejects_non_identities_and_bad_hosts() {
        assert!(valid_hostname("afds.example.test"));
        assert!(!valid_hostname("afds.example.test/path"));
        assert!(!valid_hostname("-bad"));
        assert!(valid_server_name("192.0.2.1"));
        assert!(!valid_server_name("bad name"));
        assert!(is_lower_hex(&"a".repeat(32), 32));
        assert!(!is_lower_hex(&"A".repeat(32), 32));
    }

    fn dummy(initial: LinkState) -> (Controller, mpsc::UnboundedReceiver<Command>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (
            Controller {
                state: Arc::new(Mutex::new(initial)),
                tx: Some(tx),
                handle: None,
                automatic: false,
            },
            rx,
        )
    }

    #[test]
    fn one_decision_is_accepted_and_a_second_one_is_denied() {
        let id = "a".repeat(32);
        let pending = LinkState::Pending {
            authorization_id: id.clone(),
            decision_sent: false,
        };
        let (controller, mut rx) = dummy(pending.clone());
        let mut network = Some(controller);
        assert_eq!(
            command(&format!("net-allow-{id}"), &mut network, Path::new("/")),
            "accepted"
        );
        assert_eq!(
            get_state(&network.as_ref().unwrap().state).text(),
            format!("net-approving:{id}")
        );
        assert!(matches!(rx.try_recv(), Ok(Command::Allow(got)) if got == id));
        assert_eq!(
            command(&format!("net-deny-{id}"), &mut network, Path::new("/")),
            "denied"
        );
        assert!(rx.try_recv().is_err());
        assert_eq!(
            get_state(&network.as_ref().unwrap().state).text(),
            format!("net-approving:{id}")
        );

        let (controller, mut rx) = dummy(pending);
        let mut network = Some(controller);
        assert_eq!(
            command(&format!("net-deny-{id}"), &mut network, Path::new("/")),
            "accepted"
        );
        assert_eq!(
            get_state(&network.as_ref().unwrap().state).text(),
            "net-online"
        );
        assert!(matches!(rx.try_recv(), Ok(Command::Deny(got)) if got == id));
        assert_eq!(
            command(&format!("net-allow-{id}"), &mut network, Path::new("/")),
            "denied"
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn stop_session_requires_an_active_session() {
        let session = "b".repeat(64);
        let mut network = None;
        assert_eq!(
            command("net-stop-session", &mut network, Path::new("/")),
            "denied"
        );
        let (controller, mut rx) = dummy(LinkState::Online);
        let mut network = Some(controller);
        assert_eq!(
            command("net-stop-session", &mut network, Path::new("/")),
            "denied"
        );
        assert!(rx.try_recv().is_err());
        let (controller, mut rx) = dummy(LinkState::Active {
            session_id: session.clone(),
        });
        let mut network = Some(controller);
        assert_eq!(
            command("net-stop-session", &mut network, Path::new("/")),
            "accepted"
        );
        assert!(matches!(rx.try_recv(), Ok(Command::StopSession)));
        assert_eq!(
            get_state(&network.as_ref().unwrap().state).text(),
            format!("net-stopping:{session}")
        );
        assert_eq!(
            command("net-stop-session", &mut network, Path::new("/")),
            "denied"
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn reconnect_backoff_doubles_and_is_capped() {
        let strategy = ReconnectConfig {
            enabled: true,
            initial_delay_ms: 100,
            max_delay_ms: 500,
            max_attempts: 0,
        };
        assert_eq!(reconnect_delay(&strategy, 1), 100);
        assert_eq!(reconnect_delay(&strategy, 2), 200);
        assert_eq!(reconnect_delay(&strategy, 3), 400);
        assert_eq!(reconnect_delay(&strategy, 4), 500);
        assert_eq!(reconnect_delay(&strategy, u32::MAX), 500);
    }

    #[test]
    fn asset_paths_are_absolute_or_single_local_file_names() {
        let base = Path::new("/tmp/afds-network");
        assert_eq!(
            resolve_asset(base, Path::new("ca.pem")).unwrap(),
            base.join("ca.pem")
        );
        assert_eq!(
            resolve_asset(base, Path::new("/etc/afds/ca.pem")).unwrap(),
            Path::new("/etc/afds/ca.pem")
        );
        assert!(resolve_asset(base, Path::new("../ca.pem")).is_err());
        assert!(resolve_asset(base, Path::new("sub/ca.pem")).is_err());
    }
}
