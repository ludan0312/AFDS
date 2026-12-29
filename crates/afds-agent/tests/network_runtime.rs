#![cfg(all(unix, feature = "network"))]

use afds_protocol::{
    Capability, ClientMessage, PROTOCOL_VERSION, Role, Scope, ServerMessage, StopReason,
};
use afds_synthetic_pki::{Material, Role as PkiRole, SyntheticPki};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    net::TcpStream,
    sync::watch,
    time::{sleep, timeout},
};
use tokio_rustls::{TlsConnector, client::TlsStream};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest},
};

type Ws = WebSocketStream<TlsStream<TcpStream>>;
type Res<T> = Result<T, String>;

fn string(value: impl std::fmt::Display) -> String {
    value.to_string()
}

fn cli(root: &Path, command: &str) -> Res<String> {
    let output = Command::new(env!("CARGO_BIN_EXE_afds-agent"))
        .arg(command)
        .env("AFDS_TEST_ROOT", root)
        .output()
        .map_err(string)?;
    if !output.status.success() {
        return Err(format!("agent {command} failed: {}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn cli_args(root: &Path, args: &[&str]) -> Res<String> {
    let output = Command::new(env!("CARGO_BIN_EXE_afds-agent"))
        .args(args)
        .env("AFDS_TEST_ROOT", root)
        .output()
        .map_err(string)?;
    if !output.status.success() {
        return Err(format!("agent {args:?} failed: {}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn set_blocklist(root: &Path, values: &[&str]) -> Res<String> {
    let encoded = base64::engine::general_purpose::STANDARD
        .encode(serde_json::to_vec(values).map_err(string)?);
    cli_args(root, &["blocklist-set", &encoded])
}

async fn wait_status(root: &Path, wanted: impl Fn(&str) -> bool, seconds: u64) -> Res<String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    loop {
        let value = cli(root, "net-status")?;
        if wanted(&value) {
            return Ok(value);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!("status timeout, last={value}"));
        }
        sleep(Duration::from_millis(40)).await;
    }
}

struct PhoneAgent {
    child: Option<Child>,
    stop_heartbeat: Arc<AtomicBool>,
    heartbeat: Option<JoinHandle<()>>,
}

impl PhoneAgent {
    fn start(root: &Path, heartbeat_enabled: bool) -> Res<Self> {
        let child = Command::new(env!("CARGO_BIN_EXE_afds-agent"))
            .arg("serve")
            .env("AFDS_TEST_ROOT", root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(string)?;
        for _ in 0..200 {
            if cli(root, "status").is_ok_and(|value| value == "idle") {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        if cli(root, "status")? != "idle" {
            return Err("agent did not become idle".into());
        }
        let stop_heartbeat = Arc::new(AtomicBool::new(false));
        let heartbeat = if heartbeat_enabled {
            let stop = stop_heartbeat.clone();
            let root_clone = root.to_path_buf();
            Some(thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    let _ = cli(&root_clone, "visible");
                    thread::sleep(Duration::from_millis(100));
                }
            }))
        } else {
            None
        };
        Ok(Self {
            child: Some(child),
            stop_heartbeat,
            heartbeat,
        })
    }

    fn stop_heartbeat(&mut self) {
        self.stop_heartbeat.store(true, Ordering::SeqCst);
        if let Some(handle) = self.heartbeat.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PhoneAgent {
    fn drop(&mut self) {
        self.stop_heartbeat.store(true, Ordering::SeqCst);
        if let Some(handle) = self.heartbeat.take() {
            let _ = handle.join();
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct Proxy {
    port: u16,
    stop: watch::Sender<bool>,
}

impl Proxy {
    async fn start(target_port: u16, bind_port: u16) -> Res<Self> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", bind_port))
            .await
            .map_err(string)?;
        let port = listener.local_addr().map_err(string)?.port();
        let (stop, mut stop_rx) = watch::channel(false);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    changed = stop_rx.changed() => {
                        if changed.is_err() || *stop_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        let Ok((mut client, _)) = accepted else { break; };
                        let mut connection_stop = stop_rx.clone();
                        tokio::spawn(async move {
                            let Ok(mut upstream) = TcpStream::connect(("127.0.0.1", target_port)).await else {
                                return;
                            };
                            tokio::select! {
                                _ = connection_stop.changed() => {}
                                _ = tokio::io::copy_bidirectional(&mut client, &mut upstream) => {}
                            }
                            // Dropping both streams here simulates a network drop
                            // for every active control and media connection.
                        });
                    }
                }
            }
        });
        Ok(Self { port, stop })
    }

    fn disconnect(&self) {
        let _ = self.stop.send(true);
    }
}

struct TestEnv {
    _dir: TempDir,
    pki: SyntheticPki,
    port: u16,
    network_port: u16,
    proxy: Option<Proxy>,
    root: PathBuf,
    server: Option<tokio::task::JoinHandle<afds_nas::Results<()>>>,
    phone: Option<PhoneAgent>,
}

fn free_port() -> Res<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(string)?;
    listener
        .local_addr()
        .map_err(string)
        .map(|address| address.port())
}

impl TestEnv {
    async fn start() -> Res<Self> {
        if unsafe { libc::geteuid() } != 0 {
            return Err(
                "network runtime tests need root for the test-only private-file checks".into(),
            );
        }
        let dir = tempfile::tempdir().map_err(string)?;
        let pki = afds_synthetic_pki::provision(&dir.path().join("pki")).map_err(string)?;
        let port = free_port()?;
        let policy = dir.path().join("policy.json");
        let identities = pki.policy_for(&[
            ("phone-main", PkiRole::Device, &pki.device_primary),
            ("admin-laptop", PkiRole::Client, &pki.client_primary),
        ]);
        fs::write(
            &policy,
            serde_json::to_vec_pretty(&identities).map_err(string)?,
        )
        .map_err(string)?;
        fs::set_permissions(&policy, fs::Permissions::from_mode(0o600)).map_err(string)?;
        let log_dir = dir.path().join("nas-logs");
        let config_path = dir.path().join("nas-config.json");
        let config = serde_json::json!({
            "schema_version": 1,
            "listen": format!("127.0.0.1:{port}"),
            "server_certificate": pki.server.cert,
            "server_private_key": pki.server.key,
            "client_trust_anchors": pki.client_ca,
            "identity_policy": policy,
            "log_directory": log_dir,
        });
        fs::write(
            &config_path,
            serde_json::to_vec_pretty(&config).map_err(string)?,
        )
        .map_err(string)?;
        let runtime_dir = dir.path().join("nas-runtime");
        let server =
            tokio::spawn(async move { afds_nas::server::run(config_path, runtime_dir).await });
        let mut ready = false;
        for _ in 0..300 {
            if server.is_finished() {
                return Err("in-process NAS stopped before becoming ready".into());
            }
            if tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok()
                && dir.path().join("nas-runtime/health.sock").exists()
            {
                ready = true;
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        if !ready {
            server.abort();
            return Err("in-process NAS did not become ready".into());
        }
        let root = dir.path().join("phone-root");
        fs::create_dir(&root).map_err(string)?;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).map_err(string)?;
        let module = root.join("module");
        fs::create_dir(&module).map_err(string)?;
        fs::set_permissions(&module, fs::Permissions::from_mode(0o700)).map_err(string)?;
        let root = fs::canonicalize(root).map_err(string)?;
        Ok(Self {
            _dir: dir,
            pki,
            port,
            network_port: port,
            proxy: None,
            root,
            server: Some(server),
            phone: None,
        })
    }

    fn prepare_network_dir(&self, auto_connect: bool) -> Res<PathBuf> {
        let base = self.root.join("afds");
        let network = base.join("network");
        fs::create_dir_all(&network).map_err(string)?;
        for dir in [&base, &network] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(string)?;
        }
        for (src, name) in [
            (&self.pki.server_ca, "custom-root-ca.pem"),
            (&self.pki.device_primary.cert, "custom-client-cert.pem"),
            (&self.pki.device_primary.key, "custom-client-key.pem"),
        ] {
            let dst = network.join(name);
            fs::copy(src, &dst).map_err(string)?;
            fs::set_permissions(&dst, fs::Permissions::from_mode(0o600)).map_err(string)?;
        }
        let config = serde_json::json!({
            "schema_version": 1,
            "identity": "phone-main",
            "host": "localhost",
            "port": self.network_port,
            "server_name": "localhost",
            "auto_connect": auto_connect,
            "auto_approve_synthetic": auto_connect,
            "auto_approve_real": false,
            "server_ca": "custom-root-ca.pem",
            "client_certificate": "custom-client-cert.pem",
            "client_private_key": "custom-client-key.pem",
            "blocked_packages": ["com.example.blocked"],
            "heartbeat_interval_ms": 500,
            "reconnect": {
                "enabled": auto_connect,
                "initial_delay_ms": 100,
                "max_delay_ms": 500,
                "max_attempts": 0,
            },
        });
        let config_path = network.join("config.json");
        fs::write(
            &config_path,
            serde_json::to_vec_pretty(&config).map_err(string)?,
        )
        .map_err(string)?;
        fs::set_permissions(&config_path, fs::Permissions::from_mode(0o600)).map_err(string)?;
        Ok(network)
    }

    fn start_phone(&mut self, auto_connect: bool) -> Res<()> {
        self.prepare_network_dir(auto_connect)?;
        self.phone = Some(PhoneAgent::start(&self.root, !auto_connect)?);
        Ok(())
    }

    async fn start_proxy(&mut self, bind_port: u16) -> Res<u16> {
        let proxy = Proxy::start(self.port, bind_port).await?;
        let port = proxy.port;
        self.network_port = port;
        self.proxy = Some(proxy);
        Ok(port)
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        self.phone.take();
        if let Some(server) = self.server.take() {
            server.abort();
        }
    }
}

fn client_config(
    material: Option<&Material>,
    ca_path: &Path,
    tls12_only: bool,
) -> Res<ClientConfig> {
    let mut roots = RootCertStore::empty();
    let ca_bytes = fs::read(ca_path).map_err(string)?;
    for cert in CertificateDer::pem_slice_iter(&ca_bytes) {
        roots.add(cert.map_err(string)?).map_err(string)?;
    }
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let versions: &[&'static rustls::SupportedProtocolVersion] = if tls12_only {
        &[&rustls::version::TLS12]
    } else {
        &[&rustls::version::TLS13]
    };
    let builder = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .map_err(string)?;
    if let Some(material) = material {
        let cert_bytes = fs::read(&material.cert).map_err(string)?;
        let certs = CertificateDer::pem_slice_iter(&cert_bytes)
            .collect::<Result<Vec<_>, _>>()
            .map_err(string)?;
        let key_bytes = fs::read(&material.key).map_err(string)?;
        let key = PrivateKeyDer::from_pem_slice(&key_bytes).map_err(string)?;
        builder
            .with_root_certificates(roots)
            .with_client_auth_cert(certs, key)
            .map_err(string)
    } else {
        Ok(builder.with_root_certificates(roots).with_no_client_auth())
    }
}

async fn try_connect(port: u16, config: ClientConfig, server_name: &str, path: &str) -> Res<Ws> {
    let tcp = TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(string)?;
    let name = ServerName::try_from(server_name.to_owned()).map_err(string)?;
    let tls = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
        .map_err(string)?;
    let request = format!("wss://localhost:{port}{path}")
        .into_client_request()
        .map_err(string)?;
    let (ws, _) = timeout(
        Duration::from_secs(5),
        tokio_tungstenite::client_async(request, tls),
    )
    .await
    .map_err(|_| "websocket handshake timeout".to_owned())?
    .map_err(string)?;
    Ok(ws)
}

async fn connect_as(env: &TestEnv, material: &Material, path: &str) -> Res<Ws> {
    let config = client_config(Some(material), &env.pki.server_ca, false)?;
    try_connect(env.port, config, "localhost", path).await
}

async fn send(ws: &mut Ws, message: &ClientMessage) -> Res<()> {
    ws.send(Message::Text(message.to_json().into()))
        .await
        .map_err(string)
}

async fn recv(ws: &mut Ws, milliseconds: u64) -> Res<Option<ServerMessage>> {
    loop {
        let next = timeout(Duration::from_millis(milliseconds), ws.next()).await;
        match next {
            Err(_) => return Ok(None),
            Ok(None) => return Err("control closed".into()),
            Ok(Some(Err(error))) => return Err(string(error)),
            Ok(Some(Ok(Message::Text(text)))) => {
                return ServerMessage::from_json(text.as_str())
                    .map(Some)
                    .map_err(string);
            }
            Ok(Some(Ok(Message::Ping(payload)))) => {
                ws.send(Message::Pong(payload)).await.map_err(string)?;
            }
            Ok(Some(Ok(Message::Pong(_) | Message::Frame(_)))) => {}
            Ok(Some(Ok(other))) => return Err(format!("unexpected control message {other:?}")),
        }
    }
}

async fn recv_required(ws: &mut Ws, milliseconds: u64) -> Res<ServerMessage> {
    recv(ws, milliseconds)
        .await?
        .ok_or_else(|| "timed out waiting for control message".to_owned())
}

async fn client_login(env: &TestEnv) -> Res<Ws> {
    let mut ws = connect_as(env, &env.pki.client_primary, "/v1/control").await?;
    send(&mut ws, &ClientMessage::Hello { v: 1 }).await?;
    match recv_required(&mut ws, 3000).await? {
        ServerMessage::Welcome {
            protocol_version,
            identity,
            role,
            ..
        } if protocol_version == 1 && identity == "admin-laptop" && role == Role::Client => Ok(ws),
        other => Err(format!("unexpected welcome {other:?}")),
    }
}

async fn request_session(ws: &mut Ws, request_id: &str) -> Res<String> {
    request_scopes(ws, request_id, vec![Scope::SyntheticRelay]).await
}

async fn request_scopes(ws: &mut Ws, request_id: &str, scopes: Vec<Scope>) -> Res<String> {
    send(
        ws,
        &ClientMessage::SessionRequest {
            v: PROTOCOL_VERSION,
            request_id: request_id.to_owned(),
            device_id: "phone-main".into(),
            scopes,
        },
    )
    .await?;
    loop {
        match recv_required(ws, 3000).await? {
            ServerMessage::SessionPending {
                request_id: got,
                authorization_id,
                ..
            } if got == request_id => return Ok(authorization_id),
            ServerMessage::Error {
                request_id: Some(got),
                code,
                ..
            } if got == request_id => return Err(format!("session request error {code:?}")),
            _ => {}
        }
    }
}

async fn wait_device_online(ws: &mut Ws) -> Res<()> {
    let request_id = "status-online";
    send(
        ws,
        &ClientMessage::DeviceStatus {
            v: PROTOCOL_VERSION,
            request_id: request_id.into(),
        },
    )
    .await?;
    loop {
        match recv_required(ws, 3000).await? {
            ServerMessage::DeviceStatus {
                request_id: got,
                devices,
                ..
            } if got == request_id
                && devices.iter().any(|device| {
                    device.device_id == "phone-main"
                        && device.online
                        && device.capabilities
                            == [
                                Capability::SyntheticRelay,
                                Capability::CaptureSnapshot,
                                Capability::CaptureStream,
                                Capability::UiAction,
                            ]
                }) =>
            {
                return Ok(());
            }
            ServerMessage::DeviceStatus { .. } => {
                sleep(Duration::from_millis(50)).await;
                send(
                    ws,
                    &ClientMessage::DeviceStatus {
                        v: PROTOCOL_VERSION,
                        request_id: request_id.into(),
                    },
                )
                .await?;
            }
            _ => {}
        }
    }
}

async fn expect_denied(ws: &mut Ws, authorization_id: &str) -> Res<()> {
    match recv_required(ws, 3000).await? {
        ServerMessage::SessionDenied {
            authorization_id: got,
            ..
        } if got == authorization_id => Ok(()),
        other => Err(format!("expected denied, got {other:?}")),
    }
}

async fn expect_approved(ws: &mut Ws, authorization_id: &str) -> Res<afds_protocol::SessionInfo> {
    expect_approved_scopes(ws, authorization_id, &[Scope::SyntheticRelay]).await
}

async fn expect_approved_scopes(
    ws: &mut Ws,
    authorization_id: &str,
    scopes: &[Scope],
) -> Res<afds_protocol::SessionInfo> {
    match recv_required(ws, 3000).await? {
        ServerMessage::SessionApproved {
            authorization_id: got,
            session,
            ..
        } if got == authorization_id
            && session.device_id == "phone-main"
            && session.client_id == "admin-laptop"
            && session.scopes == scopes =>
        {
            Ok(session)
        }
        other => Err(format!("expected approved, got {other:?}")),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn boot_waits_for_previous_device_connection_without_takeover() -> Res<()> {
    let mut env = TestEnv::start().await?;
    let mut old = connect_as(&env, &env.pki.device_primary, "/v1/control").await?;
    send(&mut old, &ClientMessage::Hello { v: 1 }).await?;
    assert!(matches!(
        recv_required(&mut old, 3000).await?,
        ServerMessage::Welcome { .. }
    ));
    env.start_phone(true)?;
    wait_status(
        &env.root,
        |v| v.starts_with("net-reconnecting:") && v.ends_with(":identity_busy"),
        4,
    )
    .await?;
    old.close(None).await.map_err(string)?;
    wait_status(&env.root, |v| v == "net-online", 6).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn boot_recovers_from_silent_device_without_client_request() -> Res<()> {
    let mut env = TestEnv::start().await?;
    let mut silent = connect_as(&env, &env.pki.device_primary, "/v1/control").await?;
    send(&mut silent, &ClientMessage::Hello { v: 1 }).await?;
    assert!(matches!(
        recv_required(&mut silent, 3000).await?,
        ServerMessage::Welcome { .. }
    ));
    // Keep TCP open but never read or respond to the server's probes.
    env.start_phone(true)?;
    wait_status(&env.root, |v| v.ends_with(":identity_busy"), 4).await?;
    sleep(Duration::from_secs(44)).await;
    wait_status(&env.root, |v| v == "net-online", 22).await?;
    drop(silent);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_server_name_is_terminal_even_with_backup() -> Res<()> {
    let mut env = TestEnv::start().await?;
    let path = env.prepare_network_dir(true)?.join("config.json");
    let mut cfg: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).map_err(string)?).map_err(string)?;
    cfg["server_name"] = "wrong.invalid".into();
    cfg["lan_endpoint"] = serde_json::json!({"host":"127.0.0.1","port":free_port()?});
    fs::write(path, serde_json::to_vec(&cfg).map_err(string)?).map_err(string)?;
    env.phone = Some(PhoneAgent::start(&env.root, false)?);
    wait_status(&env.root, |value| value == "net-error:hostname", 5).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_policy_rejections_are_measured_on_the_live_test_server() -> Res<()> {
    let env = TestEnv::start().await?;
    // No client certificate: the TLS/mTLS or WebSocket upgrade must fail.
    let no_cert = client_config(None, &env.pki.server_ca, false)?;
    if try_connect(env.port, no_cert, "localhost", "/v1/control")
        .await
        .is_ok()
    {
        return Err("client without a certificate was accepted".into());
    }
    // Wrong trust anchor (the client CA is not a server CA).
    let wrong_ca = client_config(Some(&env.pki.client_primary), &env.pki.client_ca, false)?;
    if try_connect(env.port, wrong_ca, "localhost", "/v1/control")
        .await
        .is_ok()
    {
        return Err("wrong server CA was accepted".into());
    }
    // Correct chain, wrong server name.
    let ok = client_config(Some(&env.pki.client_primary), &env.pki.server_ca, false)?;
    if try_connect(env.port, ok, "wrong.invalid", "/v1/control")
        .await
        .is_ok()
    {
        return Err("wrong server name was accepted".into());
    }
    // A certificate issued by the trusted client CA but not in the leaf pin
    // allowlist must not pass application authentication.
    let untrusted = client_config(Some(&env.pki.untrusted_same_ca), &env.pki.server_ca, false)?;
    if try_connect(env.port, untrusted, "localhost", "/v1/control")
        .await
        .is_ok()
    {
        return Err("unpinned client certificate was accepted".into());
    }
    // The server is TLS 1.3-only.
    let tls12 = client_config(Some(&env.pki.client_primary), &env.pki.server_ca, true)?;
    if try_connect(env.port, tls12, "localhost", "/v1/control")
        .await
        .is_ok()
    {
        return Err("TLS 1.2 was accepted".into());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_network_loop_owner_flows_and_heartbeat_expiry() -> Res<()> {
    let mut env = TestEnv::start().await?;
    env.start_phone(false)?;
    let root = env.root.clone();
    sleep(Duration::from_millis(200)).await;
    assert_eq!(cli(&root, "net-start")?, "accepted");
    wait_status(&root, |value| value == "net-online", 6).await?;
    let mut client = client_login(&env).await?;
    wait_device_online(&mut client).await?;

    // Deny path, including no automatic approval before the owner's choice.
    let auth_deny = request_session(&mut client, "deny").await?;
    wait_status(
        &root,
        |value| value == format!("net-pending:{auth_deny}"),
        4,
    )
    .await?;
    if let Some(other) = recv(&mut client, 500).await? {
        return Err(format!(
            "unexpected message before owner decision: {other:?}"
        ));
    }
    assert_eq!(cli(&root, &format!("net-deny-{auth_deny}"))?, "accepted");
    expect_denied(&mut client, &auth_deny).await?;
    wait_status(&root, |value| value == "net-online", 3).await?;

    // While a request is pending, a second request must be denied by the
    // NAS without replacing the first owner prompt.
    let auth_first = request_session(&mut client, "first").await?;
    wait_status(
        &root,
        |value| value == format!("net-pending:{auth_first}"),
        4,
    )
    .await?;
    assert_eq!(
        request_session(&mut client, "second").await.unwrap_err(),
        "session request error DeviceBusy"
    );
    if let Some(other) = recv(&mut client, 300).await? {
        return Err(format!("second request got a duplicate message: {other:?}"));
    }
    assert_eq!(cli(&root, &format!("net-deny-{auth_first}"))?, "accepted");
    expect_denied(&mut client, &auth_first).await?;

    // Approve, wait until the media-attached Active state, then verify two
    // opaque payloads are echoed byte-for-byte by the real device process.
    let auth_allow = request_session(&mut client, "allow").await?;
    wait_status(
        &root,
        |value| value == format!("net-pending:{auth_allow}"),
        4,
    )
    .await?;
    assert_eq!(cli(&root, &format!("net-allow-{auth_allow}"))?, "accepted");
    if cli(&root, &format!("net-deny-{auth_allow}")).is_ok() {
        return Err("a second action after approval submission claimed success".into());
    }
    let session = expect_approved(&mut client, &auth_allow).await?;
    wait_status(
        &root,
        |value| value == format!("net-active:{}", session.session_id),
        4,
    )
    .await?;
    let mut media = connect_as(
        &env,
        &env.pki.client_primary,
        &format!("/v1/media?session={}", session.session_id),
    )
    .await?;
    let first: Vec<u8> = (0..=255).chain([0, 255, 7, 9]).collect();
    media
        .send(Message::Binary(first.clone().into()))
        .await
        .map_err(string)?;
    let reply = timeout(Duration::from_secs(3), media.next())
        .await
        .map_err(|_| "first echo timed out".to_owned())?
        .ok_or_else(|| "media closed before echo".to_owned())?
        .map_err(string)?;
    if reply != Message::Binary(first.into()) {
        return Err("first synthetic payload was not echoed unchanged".into());
    }
    let second = b"second-frame-from-integration-test".to_vec();
    media
        .send(Message::Binary(second.clone().into()))
        .await
        .map_err(string)?;
    let reply = timeout(Duration::from_secs(3), media.next())
        .await
        .map_err(|_| "second echo timed out".to_owned())?
        .ok_or_else(|| "media closed before second echo".to_owned())?
        .map_err(string)?;
    if reply != Message::Binary(second.into()) {
        return Err("second synthetic payload was not echoed unchanged".into());
    }

    // Owner-side stop closes media and produces a stop_requested control event.
    assert_eq!(cli(&root, "net-stop-session")?, "accepted");
    match recv_required(&mut client, 3000).await? {
        ServerMessage::SessionStopped {
            session_id,
            reason: StopReason::StopRequested,
            ..
        } if session_id == session.session_id => {}
        other => return Err(format!("expected stop_requested, got {other:?}")),
    }
    let closed = timeout(Duration::from_secs(3), media.next())
        .await
        .map_err(|_| "media did not close after stop".to_owned())?;
    if let Some(Ok(Message::Binary(_))) = closed {
        return Err("media delivered data after owner stop".into());
    }
    wait_status(&root, |value| value == "net-stopped", 3).await?;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(cli(&root, "net-status")?, "net-stopped");
    assert_eq!(cli(&root, "net-start")?, "accepted");
    wait_status(&root, |value| value == "net-online", 5).await?;
    // Agent-side heartbeat enforcement: kill only the WebUI heartbeats, not
    // the agent or control connection. The outbound link must drop itself.
    env.phone.as_mut().unwrap().stop_heartbeat();
    wait_status(&root, |value| value == "net-stopped", 7).await?;
    let mut still_online = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        let request_id = "status-after-heartbeat";
        send(
            &mut client,
            &ClientMessage::DeviceStatus {
                v: PROTOCOL_VERSION,
                request_id: request_id.into(),
            },
        )
        .await?;
        let status = recv_required(&mut client, 2000).await?;
        if let ServerMessage::DeviceStatus { devices, .. } = status {
            still_online = devices
                .iter()
                .any(|device| device.device_id == "phone-main" && device.online);
            if !still_online {
                break;
            }
        }
        sleep(Duration::from_millis(100)).await;
    }
    if still_online {
        return Err("NAS still reports the device online after heartbeat expiry".into());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_pending_expiry_clears_and_late_allow_is_refused() -> Res<()> {
    let mut env = TestEnv::start().await?;
    env.start_phone(false)?;
    let root = env.root.clone();
    sleep(Duration::from_millis(200)).await;
    assert_eq!(cli(&root, "net-start")?, "accepted");
    wait_status(&root, |value| value == "net-online", 6).await?;
    let mut client = client_login(&env).await?;
    wait_device_online(&mut client).await?;
    let auth = request_session(&mut client, "expiry").await?;
    wait_status(&root, |value| value == format!("net-pending:{auth}"), 4).await?;
    let started = std::time::Instant::now();
    match recv(&mut client, 50_000).await? {
        Some(ServerMessage::SessionExpired {
            authorization_id, ..
        }) if authorization_id == auth => {}
        other => return Err(format!("expected real pending expiry, got {other:?}")),
    }
    if started.elapsed() < Duration::from_secs(44) {
        return Err("pending expired earlier than the protocol deadline".into());
    }
    wait_status(&root, |value| value == "net-online", 3).await?;
    if cli(&root, &format!("net-allow-{auth}")).is_ok() {
        return Err("late approval command was accepted after pending expiry".into());
    }
    if cli(&root, "net-status")? != "net-online" {
        return Err("late approval changed the device link state".into());
    }
    assert_eq!(
        cli(&root, "net-status")?,
        "net-online",
        "the link must survive pending expiry and late commands"
    );
    // Confirm that the expired authorization did not leave a session open:
    // the device still holds the control link for a fresh request.
    let _auth = request_session(&mut client, "after-expiry").await?;
    wait_status(&root, |value| value.starts_with("net-pending:"), 4).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auto_mode_uses_backup_for_control_and_media_and_respects_stop() -> Res<()> {
    let mut env = TestEnv::start().await?;
    // auto_connect=true: no WebUI heartbeat, no net-start, no net-allow calls.
    let path = env.prepare_network_dir(true)?.join("config.json");
    let mut cfg: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).map_err(string)?).map_err(string)?;
    cfg["port"] = free_port()?.into();
    cfg["ipv4_only"] = true.into();
    cfg["lan_endpoint"] = serde_json::json!({"host":"127.0.0.1","port":env.network_port});
    fs::write(path, serde_json::to_vec(&cfg).map_err(string)?).map_err(string)?;
    let root = env.root.clone();
    env.phone = Some(PhoneAgent::start(&root, false)?);
    wait_status(&root, |value| value == "net-online:lan", 6).await?;
    let mut client = client_login(&env).await?;
    wait_device_online(&mut client).await?;

    let auth = request_session(&mut client, "auto-allow").await?;
    let session = expect_approved(&mut client, &auth).await?;
    wait_status(
        &root,
        |value| value == format!("net-active:{}", session.session_id),
        5,
    )
    .await?;
    let mut media = connect_as(
        &env,
        &env.pki.client_primary,
        &format!("/v1/media?session={}", session.session_id),
    )
    .await?;
    let payload = b"auto-mode synthetic echo without a tap".to_vec();
    media
        .send(Message::Binary(payload.clone().into()))
        .await
        .map_err(string)?;
    let reply = timeout(Duration::from_secs(3), media.next())
        .await
        .map_err(|_| "auto-mode echo timed out".to_owned())?
        .ok_or_else(|| "media closed before auto echo".to_owned())?
        .map_err(string)?;
    if reply != Message::Binary(payload.into()) {
        return Err("auto-mode echo was not byte-identical".into());
    }
    // Manual stop requires explicit restart.
    assert_eq!(cli(&root, "net-stop-session")?, "accepted");
    match recv_required(&mut client, 3000).await? {
        ServerMessage::SessionStopped {
            session_id,
            reason: StopReason::StopRequested,
            ..
        } if session_id == session.session_id => {}
        other => return Err(format!("expected manual stop, got {other:?}")),
    }
    wait_status(&root, |value| value == "net-stopped", 3).await?;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(cli(&root, "net-status")?, "net-stopped");
    assert_eq!(cli(&root, "net-start")?, "accepted");
    wait_status(&root, |value| value == "net-online:lan", 5).await?;
    let auth2 = request_session(&mut client, "auto-allow-second").await?;
    let session2 = expect_approved(&mut client, &auth2).await?;
    wait_status(
        &root,
        |value| value == format!("net-active:{}", session2.session_id),
        5,
    )
    .await?;
    assert_eq!(cli(&root, "net-stop-session")?, "accepted");
    match recv_required(&mut client, 3000).await? {
        ServerMessage::SessionStopped {
            session_id,
            reason: StopReason::StopRequested,
            ..
        } if session_id == session2.session_id => {}
        other => return Err(format!("expected second manual stop, got {other:?}")),
    }

    wait_status(&root, |value| value == "net-stopped", 3).await?;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(cli(&root, "net-status")?, "net-stopped");
    assert_eq!(cli(&root, "net-start")?, "accepted");
    wait_status(&root, |value| value == "net-online:lan", 5).await?;
    // `stop` is the WebUI-visibility command; with an idle auto link it must
    // not tear down the persistent worker (no heartbeat exists in this test).
    assert_eq!(cli(&root, "stop")?, "idle");
    assert_eq!(cli(&root, "net-status")?, "net-online:lan");
    // Explicit manual close (`halt`, used by the red button and action.sh)
    // exits the agent and closes the auto link without another request.
    assert_eq!(cli(&root, "halt")?, "stopped");
    let mut exited = false;
    for _ in 0..50 {
        if env
            .phone
            .as_mut()
            .unwrap()
            .child
            .as_mut()
            .unwrap()
            .try_wait()
            .map_err(string)?
            .is_some()
        {
            exited = true;
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    if !exited {
        return Err("explicit halt did not stop the automatic agent".into());
    }
    // The NAS sees the device go offline after halt.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let request_id = "status-after-halt";
        send(
            &mut client,
            &ClientMessage::DeviceStatus {
                v: PROTOCOL_VERSION,
                request_id: request_id.into(),
            },
        )
        .await?;
        if let ServerMessage::DeviceStatus { devices, .. } =
            recv_required(&mut client, 2000).await?
        {
            let online = devices
                .iter()
                .any(|device| device.device_id == "phone-main" && device.online);
            if !online {
                return Ok(());
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("NAS still shows the device online after manual halt".into());
        }
        sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auto_mode_reconnects_after_drop_without_resuming_old_session() -> Res<()> {
    let mut env = TestEnv::start().await?;
    let proxy_port = env.start_proxy(0).await?;
    env.start_phone(true)?;
    let root = env.root.clone();
    wait_status(&root, |value| value == "net-online", 6).await?;
    let mut client = client_login(&env).await?;
    wait_device_online(&mut client).await?;
    let auth = request_session(&mut client, "before-drop").await?;
    let old_session = expect_approved(&mut client, &auth).await?;
    wait_status(
        &root,
        |value| value == format!("net-active:{}", old_session.session_id),
        5,
    )
    .await?;
    let mut old_media = connect_as(
        &env,
        &env.pki.client_primary,
        &format!("/v1/media?session={}", old_session.session_id),
    )
    .await?;
    old_media
        .send(Message::Binary(b"before-drop".to_vec().into()))
        .await
        .map_err(string)?;
    match timeout(Duration::from_secs(3), old_media.next()).await {
        Ok(Some(Ok(Message::Binary(data)))) if data.as_ref() == b"before-drop" => {}
        _ => return Err("baseline echo before network drop failed".into()),
    }
    let old_media_id = old_session.session_id.clone();
    let proxy = env.proxy.take().ok_or("missing proxy")?;
    proxy.disconnect();
    drop(proxy);
    // Backoff is configured at 100..500 ms; the dropped connection must enter
    // Reconnecting rather than silently staying Online or giving up.
    let reconnecting =
        wait_status(&root, |value| value.starts_with("net-reconnecting:"), 4).await?;
    if cli(&root, "net-status")? == "net-error" {
        return Err(format!(
            "auto link died instead of reconnecting: {reconnecting}"
        ));
    }
    drop(old_media);
    drop(client);
    let mut restarted = false;
    for _ in 0..40 {
        if env.start_proxy(proxy_port).await.is_ok() {
            restarted = true;
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    if !restarted {
        return Err("could not restart test proxy on the same port".into());
    }
    wait_status(&root, |value| value == "net-online", 6).await?;

    // A fresh TLS/control connection is required; the old session was ended
    // with the transport drop and must not become an authorized media again.
    let mut fresh = client_login(&env).await?;
    wait_device_online(&mut fresh).await?;
    let old_path = format!("/v1/media?session={old_media_id}");
    if let Ok(mut stale) = connect_as(&env, &env.pki.client_primary, &old_path).await {
        if let Ok(Some(Ok(Message::Binary(_)))) =
            timeout(Duration::from_millis(500), stale.next()).await
        {
            return Err("old session delivered media after reconnect".into());
        }
    }
    let auth2 = request_session(&mut fresh, "after-reconnect").await?;
    let session = expect_approved(&mut fresh, &auth2).await?;
    wait_status(
        &root,
        |value| value == format!("net-active:{}", session.session_id),
        5,
    )
    .await?;
    let mut media = connect_as(
        &env,
        &env.pki.client_primary,
        &format!("/v1/media?session={}", session.session_id),
    )
    .await?;
    let payload = b"after-reconnect-echo".to_vec();
    media
        .send(Message::Binary(payload.clone().into()))
        .await
        .map_err(string)?;
    if let Ok(Some(Ok(Message::Binary(data)))) = timeout(Duration::from_secs(3), media.next()).await
    {
        if data.as_ref() == payload {
            return Ok(());
        }
    }
    Err("fresh auto-approved echo after reconnect failed".into())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_scopes_require_owner_and_real_media_commands_are_scope_checked() -> Res<()> {
    let mut env = TestEnv::start().await?;
    env.start_phone(true)?;
    let root = env.root.clone();
    wait_status(&root, |value| value == "net-online", 6).await?;
    let mut client = client_login(&env).await?;
    wait_device_online(&mut client).await?;

    // Even in automatic synthetic mode, a real scope creates an explicit owner
    // prompt and is not approved until the local owner decision arrives.
    let auth = request_scopes(&mut client, "real-deny", vec![Scope::UiAction]).await?;
    wait_status(&root, |value| value == format!("net-pending:{auth}:r"), 4).await?;
    if let Some(message) = recv(&mut client, 500).await? {
        return Err(format!("real scope was auto-approved: {message:?}"));
    }
    assert_eq!(cli(&root, &format!("net-deny-{auth}"))?, "accepted");
    expect_denied(&mut client, &auth).await?;
    wait_status(&root, |value| value == "net-online", 3).await?;

    let auth = request_scopes(&mut client, "real-allow", vec![Scope::UiAction]).await?;
    wait_status(&root, |value| value == format!("net-pending:{auth}:r"), 4).await?;
    assert_eq!(cli(&root, &format!("net-allow-{auth}"))?, "accepted");
    let session = expect_approved_scopes(&mut client, &auth, &[Scope::UiAction]).await?;
    wait_status(
        &root,
        |value| value == format!("net-active:{}:r", session.session_id),
        5,
    )
    .await?;
    let mut media = connect_as(
        &env,
        &env.pki.client_primary,
        &format!("/v1/media?session={}", session.session_id),
    )
    .await?;

    // Command parsing and relay work on Linux; without capture.snapshot the
    // phone rejects a snapshot before trying any Android command.
    let command = br#"{"id":1,"op":"snapshot"}"#;
    media
        .send(Message::Binary(command.as_slice().into()))
        .await
        .map_err(string)?;
    let response = match timeout(Duration::from_secs(3), media.next()).await {
        Ok(Some(Ok(Message::Binary(data)))) => data,
        other => return Err(format!("no real media response: {other:?}")),
    };
    let value: serde_json::Value = serde_json::from_slice(response.as_ref()).map_err(string)?;
    if value.get("id") != Some(&serde_json::json!(1))
        || value.get("ok") != Some(&serde_json::json!(false))
        || value.get("error") != Some(&serde_json::json!("forbidden"))
    {
        return Err(format!("snapshot was not scope-denied: {value}"));
    }
    // A package in the test blocklist is forbidden before spawning anything.
    let command = br#"{"id":2,"op":"launch","package":"com.example.blocked"}"#;
    media
        .send(Message::Binary(command.as_slice().into()))
        .await
        .map_err(string)?;
    let response = match timeout(Duration::from_secs(3), media.next()).await {
        Ok(Some(Ok(Message::Binary(data)))) => data,
        other => return Err(format!("no launch rejection: {other:?}")),
    };
    let value: serde_json::Value = serde_json::from_slice(response.as_ref()).map_err(string)?;
    if value.get("ok") != Some(&serde_json::json!(false))
        || value.get("error") != Some(&serde_json::json!("forbidden"))
    {
        return Err(format!("blocklisted launch was not denied: {value}"));
    }
    // The page-editable blocklist hot-applies to the next launch in this live
    // session without changing the approved scopes/session.
    assert_eq!(
        set_blocklist(&root, &["com.tencent.mobileqq"])?,
        r#"["com.tencent.mobileqq"]"#
    );
    let command = br#"{"id":3,"op":"launch","package":"com.tencent.mobileqq"}"#;
    media
        .send(Message::Binary(command.as_slice().into()))
        .await
        .map_err(string)?;
    let response = match timeout(Duration::from_secs(3), media.next()).await {
        Ok(Some(Ok(Message::Binary(data)))) => data,
        other => return Err(format!("no dynamic blocklist rejection: {other:?}")),
    };
    let value: serde_json::Value = serde_json::from_slice(response.as_ref()).map_err(string)?;
    if value.get("ok") != Some(&serde_json::json!(false))
        || value.get("error") != Some(&serde_json::json!("forbidden"))
    {
        return Err(format!("hot blocklist launch was not denied: {value}"));
    }
    assert_eq!(cli(&root, "net-stop-session")?, "accepted");
    match recv_required(&mut client, 3000).await? {
        ServerMessage::SessionStopped {
            session_id,
            reason: StopReason::StopRequested,
            ..
        } if session_id == session.session_id => {}
        other => return Err(format!("expected real session stop, got {other:?}")),
    }
    wait_status(&root, |value| value == "net-stopped", 3).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn page_blocklist_cli_is_validated_atomic_and_persistent() -> Res<()> {
    let mut env = TestEnv::start().await?;
    env.start_phone(false)?;
    let root = &env.root;
    assert_eq!(
        cli_args(root, &["blocklist-get"])?,
        r#"["com.example.blocked"]"#
    );
    assert_eq!(
        set_blocklist(
            root,
            &[
                "com.tencent.mobileqq",
                "com.example.blocked",
                "com.tencent.mobileqq"
            ]
        )?,
        r#"["com.example.blocked","com.tencent.mobileqq"]"#
    );
    assert_eq!(
        cli_args(root, &["blocklist-get"])?,
        r#"["com.example.blocked","com.tencent.mobileqq"]"#
    );
    if cli_args(root, &["blocklist-set", "not-base64"]).is_ok() {
        return Err("invalid blocklist encoding was accepted".into());
    }
    let invalid = base64::engine::general_purpose::STANDARD.encode(br#"["bad package;rm"]"#);
    if cli_args(root, &["blocklist-set", &invalid]).is_ok() {
        return Err("invalid package name was accepted".into());
    }
    let config_path = root.join("afds/network/config.json");
    let mode = fs::metadata(&config_path)
        .map_err(string)?
        .permissions()
        .mode()
        & 0o777;
    if mode != 0o600 {
        return Err(format!("rewritten config mode is {mode:o}, expected 600"));
    }
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&config_path).map_err(string)?).map_err(string)?;
    if saved["host"] != "localhost" || saved["identity"] != "phone-main" {
        return Err(format!("rewrite lost config fields: {saved}"));
    }
    if saved["blocked_packages"]
        != serde_json::json!(["com.example.blocked", "com.tencent.mobileqq"])
    {
        return Err(format!("unexpected persisted blocklist: {saved}"));
    }
    let privacy = base64::engine::general_purpose::STANDARD
        .encode(br#"{"private_packages":["com.example.bank"],"allow_text_input":false}"#);
    let stored = cli_args(root, &["privacy-set", &privacy])?;
    if stored != r#"{"private_packages":["com.example.bank"],"allow_text_input":false}"# {
        return Err(format!("unexpected stored privacy: {stored}"));
    }
    if cli_args(root, &["privacy-get"])? != stored {
        return Err("privacy settings were not persisted".into());
    }
    let invalid = base64::engine::general_purpose::STANDARD
        .encode(br#"{"private_packages":[],"allow_text_input":true,"extra":1}"#);
    if cli_args(root, &["privacy-set", &invalid]).is_ok() {
        return Err("unknown privacy field was accepted".into());
    }
    Ok(())
}
