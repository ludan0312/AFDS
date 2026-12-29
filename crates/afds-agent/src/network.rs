//! Outbound phone connection and authorized media channels.

#[path = "enroll.rs"]
pub(crate) mod enroll;
use afds_protocol::{
    Capability, ClientMessage, ErrorCode, MAX_CONTROL_BYTES, MAX_MEDIA_BYTES, PROTOCOL_VERSION,
    Role, Scope, ServerMessage,
};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
};
use serde::{Deserialize, Serialize};
use std::{
    error::Error,
    fs, io,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    os::unix::fs::PermissionsExt,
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
        reason: &'static str,
    },
    Online,
    Backup,
    Failed(&'static str),
    Pending {
        authorization_id: String,
        decision_sent: bool,
        sensitive: bool,
    },
    Active {
        session_id: String,
        sensitive: bool,
    },
    Stopping {
        session_id: String,
        sensitive: bool,
    },
    Error,
}

impl LinkState {
    fn text(&self) -> String {
        match self {
            Self::Stopped => "net-stopped".into(),
            Self::Connecting => "net-connecting".into(),
            Self::Reconnecting {
                attempt,
                delay_ms,
                reason,
            } => {
                format!("net-reconnecting:{attempt}:{delay_ms}:{reason}")
            }
            Self::Backup => "net-online:lan".into(),
            Self::Failed(reason) => format!("net-error:{reason}"),
            Self::Online => "net-online".into(),
            Self::Pending {
                authorization_id,
                decision_sent: false,
                sensitive,
            } => format!("net-pending:{authorization_id}{}", real_suffix(*sensitive)),
            Self::Pending {
                authorization_id,
                decision_sent: true,
                sensitive,
            } => format!(
                "net-approving:{authorization_id}{}",
                real_suffix(*sensitive)
            ),
            Self::Active {
                session_id,
                sensitive,
            } => format!("net-active:{session_id}{}", real_suffix(*sensitive)),
            Self::Stopping {
                session_id,
                sensitive,
            } => format!("net-stopping:{session_id}{}", real_suffix(*sensitive)),
            Self::Error => "net-error".into(),
        }
    }
}

fn real_suffix(sensitive: bool) -> &'static str {
    if sensitive { ":r" } else { "" }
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
                    set_state(&worker_state, LinkState::Failed(diagnostic(&error)));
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

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Endpoint {
    host: String,
    port: u16,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Config {
    schema_version: u16,
    identity: String,
    host: String,
    port: u16,
    server_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lan_endpoint: Option<Endpoint>,
    #[serde(default)]
    ipv4_only: bool,
    #[serde(default)]
    auto_connect: bool,
    #[serde(default = "default_auto_approve")]
    auto_approve_synthetic: bool,
    #[serde(default = "default_auto_approve")]
    auto_approve_real: bool,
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
    #[serde(default)]
    blocked_packages: Vec<String>,
    #[serde(default)]
    privacy: PrivacyConfig,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
struct PrivacyConfig {
    private_packages: Vec<String>,
    allow_text_input: bool,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            private_packages: Vec::new(),
            allow_text_input: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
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

fn default_auto_approve() -> bool {
    true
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
        || config
            .lan_endpoint
            .as_ref()
            .is_some_and(|e| e.port == 0 || !valid_hostname(&e.host))
        || afds_protocol::validate_identity(&config.identity).is_err()
        || !valid_hostname(&config.host)
        || !valid_server_name(&config.server_name)
        || !(100..=300_000).contains(&config.heartbeat_interval_ms)
        || !(50..=300_000).contains(&config.reconnect.initial_delay_ms)
        || config.reconnect.max_delay_ms < config.reconnect.initial_delay_ms
        || config.reconnect.max_delay_ms > 300_000
        || config.reconnect.max_attempts > 10_000
        || !valid_blocklist(&config.blocked_packages)
        || !valid_blocklist(&config.privacy.private_packages)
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

fn valid_package(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 240
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'_')
        && value
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
}

fn valid_blocklist(values: &[String]) -> bool {
    values.len() <= 64 && values.iter().all(|value| valid_package(value))
}

pub fn blocklist_get_json(network_dir: &Path) -> io::Result<String> {
    let config = load_config(network_dir).map_err(|error| io::Error::other(error.to_string()))?;
    serde_json::to_string(&config.blocked_packages)
        .map_err(|error| io::Error::other(error.to_string()))
}

/// The WebUI calls this through the root-only local CLI after an explicit
/// owner edit. The config is re-read and validated before an atomic replace.
pub fn blocklist_set_json(network_dir: &Path, encoded: &str) -> io::Result<String> {
    if encoded.len() > 64 * 1024 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut values: Vec<String> =
        serde_json::from_slice(&bytes).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    if !valid_blocklist(&values) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    values.sort();
    values.dedup();
    let mut config =
        load_config(network_dir).map_err(|error| io::Error::other(error.to_string()))?;
    config.blocked_packages = values;
    let data =
        serde_json::to_vec_pretty(&config).map_err(|error| io::Error::other(error.to_string()))?;
    let path = network_dir.join("config.json");
    let temp = network_dir.join("config.json.blocklist.tmp");
    match fs::remove_file(&temp) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    file.write_all(&data)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    drop(file);
    fs::set_permissions(&temp, fs::Permissions::from_mode(0o600))?;
    verify_private_file(&temp)?;
    fs::rename(&temp, &path)?;
    load_config(network_dir).map_err(|error| io::Error::other(error.to_string()))?;
    serde_json::to_string(&config.blocked_packages)
        .map_err(|error| io::Error::other(error.to_string()))
}

pub fn privacy_get_json(network_dir: &Path) -> io::Result<String> {
    let config = load_config(network_dir).map_err(|error| io::Error::other(error.to_string()))?;
    serde_json::to_string(&config.privacy).map_err(|error| io::Error::other(error.to_string()))
}

/// Page-managed privacy settings. Only these two fields are editable from the
/// phone UI; unknown JSON fields are rejected before rewriting config.json.
pub fn privacy_set_json(network_dir: &Path, encoded: &str) -> io::Result<String> {
    if encoded.len() > 64 * 1024 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut privacy: PrivacyConfig =
        serde_json::from_slice(&bytes).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    privacy.private_packages.sort();
    privacy.private_packages.dedup();
    if !valid_blocklist(&privacy.private_packages) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut config =
        load_config(network_dir).map_err(|error| io::Error::other(error.to_string()))?;
    config.privacy = privacy;
    let data =
        serde_json::to_vec_pretty(&config).map_err(|error| io::Error::other(error.to_string()))?;
    let path = network_dir.join("config.json");
    let temp = network_dir.join("config.json.privacy.tmp");
    match fs::remove_file(&temp) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    file.write_all(&data)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    drop(file);
    fs::set_permissions(&temp, fs::Permissions::from_mode(0o600))?;
    verify_private_file(&temp)?;
    fs::rename(&temp, &path)?;
    load_config(network_dir).map_err(|error| io::Error::other(error.to_string()))?;
    serde_json::to_string(&config.privacy).map_err(|error| io::Error::other(error.to_string()))
}

/// Foreground package comes only from the system window dump. If a privacy
/// list is configured and the foreground cannot be determined we fail closed.
fn foreground_package() -> Option<String> {
    let args = vec!["-t".into(), "1".into(), "window".into(), "displays".into()];
    let output = run_android("dumpsys", &args, true).ok()?;
    let text = String::from_utf8_lossy(&output);
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("mCurrentFocus=Window{") else {
            continue;
        };
        let inside = rest.split('}').next()?;
        for token in inside.split_whitespace() {
            let Some((package, _)) = token.split_once('/') else {
                continue;
            };
            if valid_package(package) {
                return Some(package.to_string());
            }
        }
    }
    None
}

fn capture_privacy_error(network_dir: &Path) -> Option<&'static str> {
    let config = match load_config(network_dir) {
        Ok(config) => config,
        Err(_) => return Some("privacy_unavailable"),
    };
    if config.privacy.private_packages.is_empty() {
        return None;
    }
    match foreground_package() {
        Some(package) if config.privacy.private_packages.contains(&package) => {
            Some("privacy_blocked")
        }
        Some(_) => None,
        None => Some("privacy_unavailable"),
    }
}

fn text_privacy_allowed(network_dir: &Path) -> bool {
    load_config(network_dir)
        .map(|config| config.privacy.allow_text_input)
        .unwrap_or(false)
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

#[derive(Debug)]
struct Failure(&'static str);
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl Error for Failure {}

fn diagnostic(error: &BoxError) -> &'static str {
    error.downcast_ref::<Failure>().map_or("link", |e| e.0)
}

async fn dial(host: &str, port: u16, ipv4_only: bool) -> Result<TcpStream> {
    let resolved = timeout(
        Duration::from_secs(4),
        tokio::net::lookup_host((host, port)),
    )
    .await
    .map_err(|_| Failure("dns_timeout"))?
    .map_err(|_| Failure("dns"))?;
    let (v4, v6): (Vec<_>, Vec<_>) = resolved.partition(|a| a.is_ipv4());
    let mut reason = "dns_empty";
    for index in 0..2 {
        for addr in [v4.get(index), v6.get(index)].into_iter().flatten() {
            if ipv4_only && addr.is_ipv6() {
                continue;
            }
            reason = match timeout(Duration::from_secs(2), TcpStream::connect(addr)).await {
                Ok(Ok(tcp)) => return Ok(tcp),
                Ok(Err(e)) if e.kind() == io::ErrorKind::ConnectionRefused => "tcp_refused",
                Ok(Err(e)) if e.kind() != io::ErrorKind::TimedOut => "tcp",
                _ => "tcp_timeout",
            };
        }
    }
    Err(Failure(reason).into())
}

async fn connect_ws(
    tls: &Arc<ClientConfig>,
    config: &Config,
    path: &str,
    backup: bool,
) -> Result<Ws> {
    let (host, port) = if backup {
        let ep = config.lan_endpoint.as_ref().ok_or(Failure("config"))?;
        (&ep.host, ep.port)
    } else {
        (&config.host, config.port)
    };
    let tcp = dial(host, port, config.ipv4_only).await?;
    let server_name =
        ServerName::try_from(config.server_name.clone()).map_err(|_| Failure("hostname"))?;
    let tls_stream = timeout(
        IO_TIMEOUT,
        TlsConnector::from(tls.clone()).connect(server_name, tcp),
    )
    .await
    .map_err(|_| Failure("tls_timeout"))?
    .map_err(|e| {
        use rustls::{CertificateError::*, Error::InvalidCertificate};
        match e
            .get_ref()
            .and_then(|cause| cause.downcast_ref::<rustls::Error>())
        {
            Some(InvalidCertificate(NotValidForName | NotValidForNameContext { .. })) => {
                Failure("hostname")
            }
            Some(InvalidCertificate(_)) => Failure("certificate"),
            _ => Failure("tls"),
        }
    })?;
    let request = format!("wss://{}:{}{}", config.host, config.port, path).into_client_request()?;
    let (ws, _) = timeout(
        IO_TIMEOUT,
        tokio_tungstenite::client_async_with_config(request, tls_stream, Some(websocket_config())),
    )
    .await
    .map_err(|_| Failure("ws_timeout"))?
    .map_err(|_| Failure("ws"))?;
    Ok(ws)
}

async fn open_control(tls: &Arc<ClientConfig>, config: &Config) -> Result<(Ws, bool)> {
    let (mut ws, backup) = match connect_ws(tls, config, "/v1/control", false).await {
        Ok(ws) => (ws, false),
        Err(e)
            if config.lan_endpoint.is_some()
                && matches!(
                    diagnostic(&e),
                    "dns_timeout" | "dns" | "dns_empty" | "tcp" | "tcp_refused" | "tcp_timeout"
                ) =>
        {
            (connect_ws(tls, config, "/v1/control", true).await?, true)
        }
        Err(e) => return Err(e),
    };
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
                        return Ok((ws, backup));
                    }
                    // A previous TCP connection can outlive a reboot. Never evict it.
                    ServerMessage::Error {
                        code: ErrorCode::IdentityAlreadyConnected,
                        ..
                    } => return Err(Failure("identity_busy").into()),
                    _ => return Err(Failure("auth").into()),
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
            biased;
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

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum RealCommand {
    Snapshot {
        id: u64,
    },
    Tap {
        id: u64,
        x: u32,
        y: u32,
    },
    Swipe {
        id: u64,
        x1: u32,
        y1: u32,
        x2: u32,
        y2: u32,
        duration_ms: u32,
    },
    Key {
        id: u64,
        key: String,
    },
    Text {
        id: u64,
        text: String,
    },
    StreamStart {
        id: u64,
        frames: u32,
        interval_ms: u32,
    },
    Launch {
        id: u64,
        package: String,
    },
}

impl RealCommand {
    fn id(&self) -> u64 {
        match self {
            Self::Snapshot { id }
            | Self::Tap { id, .. }
            | Self::Swipe { id, .. }
            | Self::Key { id, .. }
            | Self::Text { id, .. }
            | Self::StreamStart { id, .. }
            | Self::Launch { id, .. } => *id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionKind {
    Synthetic,
    Real {
        snapshot: bool,
        action: bool,
        stream: bool,
    },
}

impl SessionKind {
    fn sensitive(self) -> bool {
        !matches!(self, Self::Synthetic)
    }
}

fn classify_scopes(scopes: &[Scope]) -> Option<SessionKind> {
    if scopes == [Scope::SyntheticRelay] {
        return Some(SessionKind::Synthetic);
    }
    if !scopes.is_empty()
        && scopes.iter().all(|scope| {
            matches!(
                scope,
                Scope::CaptureSnapshot | Scope::CaptureStream | Scope::UiAction
            )
        })
    {
        return Some(SessionKind::Real {
            snapshot: scopes.contains(&Scope::CaptureSnapshot),
            action: scopes.contains(&Scope::UiAction),
            stream: scopes.contains(&Scope::CaptureStream),
        });
    }
    None
}

fn run_android(program: &str, args: &[String], capture_stdout: bool) -> io::Result<Vec<u8>> {
    let mut command = std::process::Command::new(format!("/system/bin/{program}"));
    command.args(args);
    command.stdout(if capture_stdout {
        std::process::Stdio::piped()
    } else {
        std::process::Stdio::null()
    });
    let child = crate::media::spawn(&mut command)?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(io::Error::other("device command failed"));
    }
    Ok(output.stdout)
}

async fn real_media(
    ws: Ws,
    mut stop: watch::Receiver<bool>,
    allow_snapshot: bool,
    allow_stream: bool,
    allow_action: bool,
    network_dir: PathBuf,
) {
    let (mut sink, mut stream) = ws.split();
    loop {
        tokio::select! {
            biased;
            _ = stop.changed() => break,
            message = stream.next() => {
                let Some(Ok(Message::Binary(data))) = message else { break; };
                let command: RealCommand = match serde_json::from_slice(data.as_ref()) {
                    Ok(command) => command,
                    Err(_) => {
                        let error = serde_json::json!({"id":0,"ok":false,"error":"invalid"});
                        if sink.send(Message::Binary(error.to_string().into_bytes().into())).await.is_err() { break; }
                        continue;
                    }
                };
                let id = command.id();
                if let RealCommand::StreamStart {
                    frames,
                    interval_ms,
                    ..
                } = &command
                {
                    let (frames, interval_ms) = (*frames, *interval_ms);
                    let invalid = !allow_stream
                        || frames == 0
                        || frames > 30
                        || !(200..=5_000).contains(&interval_ms)
                        || u64::from(frames.saturating_sub(1)) * u64::from(interval_ms) > 30_000;
                    if invalid {
                        let error = serde_json::json!({"id": id, "ok": false, "error": if allow_stream { "invalid" } else { "forbidden" }});
                        if sink.send(Message::Binary(error.to_string().into_bytes().into())).await.is_err() {
                            return;
                        }
                        continue;
                    }
                    let mut sent = 0u32;
                    let mut failed = false;
                    for frame in 0..frames {
                        if *stop.borrow() {
                            failed = true;
                            break;
                        }
                        if let Some(error) = capture_privacy_error(&network_dir) {
                            let response = serde_json::json!({"id": id, "ok": false, "error": error});
                            let _ = sink
                                .send(Message::Binary(response.to_string().into_bytes().into()))
                                .await;
                            failed = true;
                            break;
                        }
                        let image = match tokio::task::spawn_blocking(|| {
                            run_android("screencap", &["-p".into()], true)
                        })
                        .await
                        {
                            Ok(Ok(bytes))
                                if bytes.len() <= 16 * 1024 * 1024
                                    && bytes.starts_with(b"\x89PNG\r\n\x1a\n") =>
                            {
                                bytes
                            }
                            _ => {
                                let error = serde_json::json!({"id": id, "ok": false, "error": "capture_failed"});
                                let _ = sink
                                    .send(Message::Binary(error.to_string().into_bytes().into()))
                                    .await;
                                failed = true;
                                break;
                            }
                        };
                        let encoded = base64::engine::general_purpose::STANDARD.encode(&image);
                        let chunks: Vec<_> = encoded.as_bytes().chunks(96 * 1024).collect();
                        let total = chunks.len();
                        for (index, chunk) in chunks.into_iter().enumerate() {
                            let response = serde_json::json!({
                                "id": id, "ok": true, "type": "stream.frame",
                                "frame": frame, "frames": frames,
                                "chunk": index, "chunks": total,
                                "total_bytes": image.len(), "data": String::from_utf8_lossy(chunk)
                            });
                            if sink
                                .send(Message::Binary(response.to_string().into_bytes().into()))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                        sent += 1;
                        if frame + 1 < frames {
                            tokio::time::sleep(Duration::from_millis(u64::from(interval_ms))).await;
                        }
                    }
                    if !failed && sent == frames {
                        let end = serde_json::json!({"id": id, "ok": true, "type": "stream.end", "frames": sent});
                        if sink
                            .send(Message::Binary(end.to_string().into_bytes().into()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    continue;
                }
                let result: std::result::Result<Option<Vec<u8>>, &'static str> = match command {
                    RealCommand::Snapshot { .. } if !allow_snapshot => Err("forbidden"),
                    RealCommand::Snapshot { .. } => {
                        if let Some(error) = capture_privacy_error(&network_dir) { Err(error) } else { match tokio::task::spawn_blocking(|| run_android("screencap", &["-p".into()], true)).await {
                            Ok(Ok(bytes)) if bytes.len() <= 16 * 1024 * 1024
                                && bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Ok(Some(bytes)),
                            _ => Err("capture_failed"),
                        } }
                    }
                    RealCommand::StreamStart { .. } => unreachable!(),
                    RealCommand::Tap { .. } if !allow_action => Err("forbidden"),
                    RealCommand::Tap { x, y, .. } if x > 20_000 || y > 20_000 => Err("invalid"),
                    RealCommand::Tap { x, y, .. } => {
                        let args = vec!["tap".into(), x.to_string(), y.to_string()];
                        match tokio::task::spawn_blocking(move || run_android("input", &args, false)).await {
                            Ok(Ok(_)) => Ok(None),
                            _ => Err("action_failed"),
                        }
                    }
                    RealCommand::Swipe { .. } if !allow_action => Err("forbidden"),
                    RealCommand::Swipe { x1, y1, x2, y2, duration_ms, .. }
                        if x1 > 20_000 || y1 > 20_000 || x2 > 20_000 || y2 > 20_000
                            || !(1..=5_000).contains(&duration_ms) => Err("invalid"),
                    RealCommand::Swipe { x1, y1, x2, y2, duration_ms, .. } => {
                        let args = vec!["swipe".into(), x1.to_string(), y1.to_string(), x2.to_string(), y2.to_string(), duration_ms.to_string()];
                        match tokio::task::spawn_blocking(move || run_android("input", &args, false)).await {
                            Ok(Ok(_)) => Ok(None),
                            _ => Err("action_failed"),
                        }
                    }
                    RealCommand::Key { .. } if !allow_action => Err("forbidden"),
                    RealCommand::Key { key, .. } => {
                        let code = match key.as_str() {
                            "back" => "4",
                            "home" => "3",
                            "enter" => "66",
                            _ => "",
                        };
                        if code.is_empty() { Err("invalid") } else {
                            let args = vec!["keyevent".into(), code.into()];
                            match tokio::task::spawn_blocking(move || run_android("input", &args, false)).await {
                                Ok(Ok(_)) => Ok(None),
                                _ => Err("action_failed"),
                            }
                        }
                    }
                    RealCommand::Text { .. } if !allow_action => Err("forbidden"),
                    RealCommand::Text { .. } if !text_privacy_allowed(&network_dir) => {
                        Err("forbidden")
                    }
                    RealCommand::Text { text, .. }
                        if text.is_empty()
                            || text.len() > 2048
                            || text.chars().any(char::is_control) =>
                    {
                        Err("invalid")
                    }
                    RealCommand::Text { text, .. } => {
                        // Android's `input text` command uses %s for spaces.
                        let encoded = text.replace(' ', "%s");
                        let args = vec!["text".into(), encoded];
                        match tokio::task::spawn_blocking(move || {
                            run_android("input", &args, false)
                        })
                        .await
                        {
                            Ok(Ok(_)) => Ok(None),
                            _ => Err("action_failed"),
                        }
                    }
                    RealCommand::Launch { .. } if !allow_action => Err("forbidden"),
                    RealCommand::Launch { package, .. } if !valid_package(&package) => Err("invalid"),
                    RealCommand::Launch { package, .. }
                        if load_config(&network_dir).map_or(true, |current| {
                            current.blocked_packages.iter().any(|blocked| blocked == &package)
                        }) => Err("forbidden"),
                    RealCommand::Launch { package, .. } => {
                        let args = vec!["-p".into(), package, "-c".into(), "android.intent.category.LAUNCHER".into(), "1".into()];
                        match tokio::task::spawn_blocking(move || run_android("monkey", &args, false)).await {
                            Ok(Ok(_)) => Ok(None),
                            _ => Err("action_failed"),
                        }
                    }
                };
                match result {
                    Ok(None) => {
                        let ack = serde_json::json!({"id": id, "ok": true});
                        if sink.send(Message::Binary(ack.to_string().into_bytes().into())).await.is_err() { break; }
                    }
                    Ok(Some(image)) => {
                        let encoded = base64::engine::general_purpose::STANDARD.encode(&image);
                        let chunk_size = 96 * 1024;
                        let chunks: Vec<_> = encoded.as_bytes().chunks(chunk_size).collect();
                        let total = chunks.len();
                        for (index, chunk) in chunks.into_iter().enumerate() {
                            let response = serde_json::json!({
                                "id": id, "ok": true, "type": "snapshot",
                                "chunk": index, "chunks": total,
                                "total_bytes": image.len(), "data": String::from_utf8_lossy(chunk)
                            });
                            if sink.send(Message::Binary(response.to_string().into_bytes().into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(error) => {
                        let response = serde_json::json!({"id": id, "ok": false, "error": error});
                        if sink.send(Message::Binary(response.to_string().into_bytes().into())).await.is_err() { break; }
                    }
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
    network_dir: &Path,
    state: &SharedState,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    connected: &mut bool,
) -> Result<()> {
    let (control, backup) = tokio::select! {
        biased;
        _ = commands.recv() => {
            // Only stop/shutdown commands are valid while dialing.
            set_state(state, LinkState::Stopped);
            return Ok(());
        }
        result = open_control(tls, config) => result?,
    };
    let online = if backup {
        LinkState::Backup
    } else {
        LinkState::Online
    };
    let (mut sink, mut stream) = control.split();
    sink.send(Message::Text(
        ClientMessage::DeviceReady {
            v: PROTOCOL_VERSION,
            capabilities: vec![
                Capability::SyntheticRelay,
                Capability::CaptureSnapshot,
                Capability::CaptureStream,
                Capability::UiAction,
            ],
        }
        .to_json()
        .into(),
    ))
    .await?;
    set_state(state, online.clone());
    *connected = true;

    let mut pending: Option<(String, bool, SessionKind)> = None;
    let mut active: Option<(String, watch::Sender<bool>, SessionKind)> = None;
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
                                if !is_lower_hex(&authorization_id, AUTHORIZATION_BYTES) {
                                    return Err(io::Error::from(io::ErrorKind::InvalidData).into());
                                }
                                let Some(kind) = classify_scopes(&scopes) else {
                                    send_client(
                                        &mut sink,
                                        ClientMessage::SessionDecide {
                                            v: PROTOCOL_VERSION,
                                            authorization_id,
                                            decision: afds_protocol::Decision::Deny,
                                        },
                                    )
                                    .await?;
                                    continue;
                                };
                                if pending.is_none() && active.is_none() {
                                    let automatic = match kind {
                                        SessionKind::Synthetic => config.auto_approve_synthetic,
                                        SessionKind::Real { .. } => config.auto_approve_real,
                                    };
                                    pending = Some((authorization_id.clone(), automatic, kind));
                                    set_state(
                                        state,
                                        LinkState::Pending {
                                            authorization_id: authorization_id.clone(),
                                            decision_sent: automatic,
                                            sensitive: kind.sensitive(),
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
                                let Some((current, sent, kind)) = pending.as_ref() else {
                                    return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
                                };
                                if current != &authorization_id
                                    || !*sent
                                    || session.device_id != config.identity
                                    || classify_scopes(&session.scopes) != Some(*kind)
                                    || !is_lower_hex(&session.session_id, SESSION_BYTES)
                                {
                                    return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
                                }
                                let kind = *kind;
                                pending = None;
                                let session_id = session.session_id;
                                let media = connect_ws(
                                    tls,
                                    config,
                                    &format!("/v1/media?session={session_id}"),
                                    backup,
                                )
                                .await?;
                                let (stop_tx, stop_rx) = watch::channel(false);
                                match kind {
                                    SessionKind::Synthetic => {
                                        tokio::spawn(echo_media(media, stop_rx));
                                    }
                                    SessionKind::Real {
                                        snapshot,
                                        action,
                                        stream,
                                    } => {
                                        tokio::spawn(real_media(
                                            media,
                                            stop_rx,
                                            snapshot,
                                            stream,
                                            action,
                                            network_dir.to_path_buf(),
                                        ));
                                    }
                                }
                                active = Some((session_id.clone(), stop_tx, kind));
                                // Publish Active only after the device media
                                // WSS is attached; before this it still reads
                                // as "approved, waiting for NAS confirmation".
                                set_state(
                                    state,
                                    LinkState::Active {
                                        session_id,
                                        sensitive: kind.sensitive(),
                                    },
                                );
                            }
                            ServerMessage::SessionExpired {
                                authorization_id,
                                ..
                            } => {
                                if pending
                                    .as_ref()
                                    .is_some_and(|(current, _, _)| current == &authorization_id)
                                {
                                    pending = None;
                                    set_state(state, online.clone());
                                }
                            }
                            ServerMessage::SessionStopped { session_id, .. } => {
                                if let Some((current, _, _)) = active.as_ref()
                                    && current == &session_id
                                    && let Some((_, stop_tx, _)) = active.take()
                                {
                                    let _ = stop_tx.send(true);
                                    set_state(state, online.clone());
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
                                        set_state(state, online.clone());
                                    }
                                }
                                ErrorCode::UnknownSession => {
                                    if let Some((_, stop_tx, _)) = active.take() {
                                        let _ = stop_tx.send(true);
                                    }
                                    pending = None;
                                    set_state(state, online.clone());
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
                        if let Some((current, sent, kind)) = pending.as_mut()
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
                                    sensitive: kind.sensitive(),
                                },
                            );
                        }
                    }
                    Some(Command::Deny(authorization_id)) => {
                        let matches = pending.as_ref().is_some_and(
                            |(current, sent, _)| current == &authorization_id && !*sent,
                        );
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
                            set_state(state, online.clone());
                        }
                    }
                    Some(Command::StopSession) => {
                        // End the worker even if the peer has already disappeared.
                        // Otherwise automatic approval could undo the owner's stop.
                        if let Some((session_id, stop_tx, _)) = active.take() {
                            let _ = stop_tx.send(true);
                            let _ = timeout(Duration::from_secs(1), send_client(
                                &mut sink, ClientMessage::SessionStop { v: PROTOCOL_VERSION, session_id }
                            )).await;
                        }
                        set_state(state, LinkState::Stopped);
                        return Ok(());
                    }
                    Some(Command::Shutdown) | None => {
                        if let Some((_, stop_tx, _)) = active.take() {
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
    let config = load_config(&network_dir).map_err(|_| Failure("config"))?;
    tokio::spawn(enroll::maintain(network_dir.clone()));
    let mut failures = 0u32;
    loop {
        let tls = load_tls(&network_dir, &config).map_err(|_| Failure("credentials"))?;
        let mut connected = false;
        match run_connection(
            &config,
            &tls,
            &network_dir,
            state,
            &mut commands,
            &mut connected,
        )
        .await
        {
            Ok(()) => return Ok(()),
            Err(error) => {
                if !config.reconnect.enabled
                    || matches!(diagnostic(&error), "certificate" | "hostname" | "auth")
                {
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
                        reason: diagnostic(&error),
                        delay_ms,
                    },
                );
                let sleep = tokio::time::sleep(Duration::from_millis(delay_ms));
                tokio::pin!(sleep);
                loop {
                    tokio::select! {
                        _ = &mut sleep => break,
                        command = commands.recv() => match command {
                            Some(Command::Shutdown | Command::StopSession) | None => {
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
        if let LinkState::Active {
            session_id,
            sensitive,
        } = get_state(&current.state)
        {
            // Publish before enqueue: a fast worker can finish before send returns.
            set_state(
                &current.state,
                LinkState::Stopping {
                    session_id,
                    sensitive,
                },
            );
            if current.send(Command::StopSession) {
                return "accepted".into();
            }
            set_state(&current.state, LinkState::Error);
            return "denied".into();
        }
        return "denied".into();
    }
    if let Some(id) = word.strip_prefix("net-allow-") {
        let LinkState::Pending {
            authorization_id,
            decision_sent: false,
            sensitive,
        } = get_state(&current.state)
        else {
            return "denied".into();
        };
        if !is_lower_hex(id, AUTHORIZATION_BYTES) || authorization_id != id {
            return "denied".into();
        }
        // Mark the decision before queuing it so a second UI/CLI action can
        // never receive "accepted" for a command the worker will ignore.
        set_state(
            &current.state,
            LinkState::Pending {
                authorization_id: id.to_owned(),
                decision_sent: true,
                sensitive,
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
        let LinkState::Pending {
            authorization_id,
            decision_sent: false,
            ..
        } = get_state(&current.state)
        else {
            return "denied".into();
        };
        if !is_lower_hex(id, AUTHORIZATION_BYTES) || authorization_id != id {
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
                reason: "tcp_timeout",
            },
            LinkState::Online,
            LinkState::Error,
            LinkState::Pending {
                authorization_id: "a".repeat(32),
                decision_sent: false,
                sensitive: false,
            },
            LinkState::Pending {
                authorization_id: "a".repeat(32),
                decision_sent: true,
                sensitive: false,
            },
            LinkState::Active {
                session_id: "b".repeat(64),
                sensitive: false,
            },
            LinkState::Stopping {
                session_id: "b".repeat(64),
                sensitive: false,
            },
            LinkState::Pending {
                authorization_id: "a".repeat(32),
                decision_sent: false,
                sensitive: true,
            },
            LinkState::Active {
                session_id: "b".repeat(64),
                sensitive: true,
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
            sensitive: false,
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
            sensitive: false,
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
    fn real_scopes_are_classified_separately_from_synthetic_and_invalid_mixes() {
        assert_eq!(
            classify_scopes(&[Scope::SyntheticRelay]),
            Some(SessionKind::Synthetic)
        );
        assert_eq!(
            classify_scopes(&[Scope::CaptureSnapshot, Scope::UiAction]),
            Some(SessionKind::Real {
                snapshot: true,
                action: true,
                stream: false,
            })
        );
        assert_eq!(
            classify_scopes(&[Scope::UiAction]),
            Some(SessionKind::Real {
                snapshot: false,
                action: true,
                stream: false,
            })
        );
        assert_eq!(
            classify_scopes(&[Scope::CaptureStream]),
            Some(SessionKind::Real {
                snapshot: false,
                action: false,
                stream: true,
            })
        );
        assert_eq!(
            classify_scopes(&[Scope::SyntheticRelay, Scope::UiAction]),
            None
        );
    }

    #[test]
    fn real_text_command_is_parsed_and_enter_is_a_navigation_key() {
        let command: RealCommand =
            serde_json::from_str(r#"{"id":9,"op":"text","text":"hello world"}"#).unwrap();
        assert_eq!(command.id(), 9);
        assert!(matches!(command, RealCommand::Text { text, .. } if text == "hello world"));
        let key: RealCommand =
            serde_json::from_str(r#"{"id":10,"op":"key","key":"enter"}"#).unwrap();
        assert!(matches!(key, RealCommand::Key { key, .. } if key == "enter"));
        let stream: RealCommand =
            serde_json::from_str(r#"{"id":11,"op":"stream_start","frames":3,"interval_ms":250}"#)
                .unwrap();
        assert!(matches!(
            stream,
            RealCommand::StreamStart {
                frames: 3,
                interval_ms: 250,
                ..
            }
        ));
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
