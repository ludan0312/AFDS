#![allow(dead_code)]

use afds_protocol::{ClientMessage, ServerMessage};
use afds_synthetic_pki::{Material, SyntheticPki};
use futures_util::{SinkExt, StreamExt};
use rustls::{
    RootCertStore,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    net::TcpStream,
    time::{sleep, timeout},
};
use tokio_rustls::{TlsConnector, client::TlsStream};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest},
};

pub type Ws = WebSocketStream<TlsStream<TcpStream>>;
pub type TRes<T> = Result<T, String>;

pub struct Harness {
    pub dir: TempDir,
    pub pki: SyntheticPki,
    pub config_path: PathBuf,
    pub runtime_dir: PathBuf,
    pub log_dir: PathBuf,
    pub port: u16,
    child: Child,
}

impl Harness {
    pub async fn start() -> TRes<Self> {
        let dir = tempfile::tempdir().map_err(string)?;
        let pki = afds_synthetic_pki::provision(&dir.path().join("pki")).map_err(string)?;
        let config_path = dir.path().join("config.json");
        let runtime_dir = dir.path().join("runtime");
        let log_dir = dir.path().join("logs");
        let port = {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(string)?;
            listener.local_addr().map_err(string)?.port()
        };
        let policy_path = dir.path().join("policy.json");
        fs::write(
            &policy_path,
            serde_json::to_vec_pretty(&pki.default_policy()).map_err(string)?,
        )
        .map_err(string)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&policy_path, fs::Permissions::from_mode(0o600)).map_err(string)?;
        }
        let config = serde_json::json!({
            "schema_version": 1,
            "listen": format!("127.0.0.1:{port}"),
            "server_certificate": pki.server.cert,
            "server_private_key": pki.server.key,
            "client_trust_anchors": pki.client_ca,
            "identity_policy": policy_path,
            "log_directory": log_dir,
        });
        fs::write(
            &config_path,
            serde_json::to_vec_pretty(&config).map_err(string)?,
        )
        .map_err(string)?;
        let child = spawn_server(&config_path, &runtime_dir)?;
        let mut harness = Self {
            dir,
            pki,
            config_path,
            runtime_dir,
            log_dir,
            port,
            child,
        };
        harness.wait_ready().await?;
        Ok(harness)
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn exit_status(&mut self) -> Option<std::process::ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    async fn wait_ready(&mut self) -> TRes<()> {
        for _ in 0..240 {
            if let Some(status) = self.child.try_wait().map_err(string)? {
                return Err(format!("server exited early: {status}"));
            }
            if TcpStream::connect(("127.0.0.1", self.port)).await.is_ok()
                && self.runtime_dir.join("health.sock").exists()
            {
                return Ok(());
            }
            sleep(Duration::from_millis(25)).await;
        }
        Err("server did not become ready".into())
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    pub async fn restart(&mut self) -> TRes<()> {
        self.stop();
        self.child = spawn_server(&self.config_path, &self.runtime_dir)?;
        self.wait_ready().await
    }

    pub fn policy_path(&self) -> PathBuf {
        self.dir.path().join("policy.json")
    }

    pub fn write_policy(&self, value: &serde_json::Value) -> TRes<()> {
        fs::write(
            self.policy_path(),
            serde_json::to_vec_pretty(value).map_err(string)?,
        )
        .map_err(string)
    }

    pub fn send_hup(&self) {
        #[cfg(unix)]
        unsafe {
            libc::kill(self.pid() as i32, libc::SIGHUP);
        }
    }

    pub fn log_text(&self) -> String {
        let Ok(entries) = fs::read_dir(&self.log_dir) else {
            return String::new();
        };
        let mut paths: Vec<_> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("status-") && name.ends_with(".log"))
            })
            .collect();
        paths.sort();
        paths
            .iter()
            .filter_map(|path| fs::read_to_string(path).ok())
            .collect::<Vec<_>>()
            .join("")
    }

    pub fn log_count(&self, event: &str) -> usize {
        self.log_text()
            .lines()
            .filter(|line| line.ends_with(&format!(" {event}")))
            .count()
    }

    pub async fn wait_log_count(&self, event: &str, count: usize) -> TRes<()> {
        for _ in 0..200 {
            if self.log_count(event) >= count {
                return Ok(());
            }
            sleep(Duration::from_millis(20)).await;
        }
        Err(format!("log event {event} did not reach {count}"))
    }

    pub fn healthcheck(&self) -> TRes<()> {
        let output = Command::new(env!("CARGO_BIN_EXE_afds-nas"))
            .arg("healthcheck")
            .arg("--socket")
            .arg(self.runtime_dir.join("health.sock"))
            .output()
            .map_err(string)?;
        if output.status.success() {
            Ok(())
        } else {
            Err("healthcheck failed".into())
        }
    }

    pub async fn connect(&self, path: &str, material: Option<&Material>) -> TRes<Ws> {
        let config = self.client_config(material, false)?;
        let tcp = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .map_err(string)?;
        let tls = TlsConnector::from(Arc::new(config))
            .connect(ServerName::try_from("localhost").map_err(string)?, tcp)
            .await
            .map_err(string)?;
        let request = format!("wss://localhost:{}{}", self.port, path)
            .into_client_request()
            .map_err(string)?;
        let (ws, _) = tokio_tungstenite::client_async(request, tls)
            .await
            .map_err(string)?;
        Ok(ws)
    }

    pub fn client_config(
        &self,
        material: Option<&Material>,
        tls12_only: bool,
    ) -> TRes<rustls::ClientConfig> {
        let mut roots = RootCertStore::empty();
        let ca_bytes = fs::read(&self.pki.server_ca).map_err(string)?;
        let ca_certs = CertificateDer::pem_slice_iter(&ca_bytes)
            .collect::<Result<Vec<_>, _>>()
            .map_err(string)?;
        for cert in ca_certs {
            roots.add(cert).map_err(string)?;
        }
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let versions: &[&'static rustls::SupportedProtocolVersion] = if tls12_only {
            &[&rustls::version::TLS12]
        } else {
            &[&rustls::version::TLS13]
        };
        let builder = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(versions)
            .map_err(string)?;
        if let Some(material) = material {
            let cert_bytes = fs::read(&material.cert).map_err(string)?;
            let certs = CertificateDer::pem_slice_iter(&cert_bytes)
                .collect::<Result<Vec<_>, _>>()
                .map_err(string)?;
            let key_bytes = fs::read(&material.key).map_err(string)?;
            let key = PrivateKeyDer::from_pem_slice(&key_bytes).map_err(string)?;
            Ok(builder
                .with_root_certificates(roots)
                .with_client_auth_cert(certs, key)
                .map_err(string)?)
        } else {
            Ok(builder.with_root_certificates(roots).with_no_client_auth())
        }
    }

    pub async fn connect_tls12_attempt(&self, material: &Material) -> TRes<()> {
        let config = self.client_config(Some(material), true)?;
        let tcp = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .map_err(string)?;
        match TlsConnector::from(Arc::new(config))
            .connect(ServerName::try_from("localhost").map_err(string)?, tcp)
            .await
        {
            Ok(_) => Err("TLS 1.2 unexpectedly accepted".into()),
            Err(_) => Ok(()),
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_server(config_path: &Path, runtime_dir: &Path) -> TRes<Child> {
    Command::new(env!("CARGO_BIN_EXE_afds-nas"))
        .arg("serve")
        .arg("--config")
        .arg(config_path)
        .arg("--runtime-dir")
        .arg(runtime_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(string)
}

fn string(value: impl std::fmt::Display) -> String {
    value.to_string()
}

pub async fn hello(ws: &mut Ws, identity: &str, role: afds_protocol::Role) -> TRes<()> {
    send(ws, &ClientMessage::Hello { v: 1 }).await?;
    match recv(ws).await? {
        ServerMessage::Welcome {
            identity: got,
            role: got_role,
            protocol_version,
            ..
        } if got == identity && got_role == role && protocol_version == 1 => Ok(()),
        other => Err(format!("unexpected welcome: {other:?}")),
    }
}

pub async fn send(ws: &mut Ws, message: &ClientMessage) -> TRes<()> {
    ws.send(Message::Text(message.to_json().into()))
        .await
        .map_err(string)
}

pub async fn send_raw(ws: &mut Ws, text: &str) -> TRes<()> {
    ws.send(Message::Text(text.to_owned().into()))
        .await
        .map_err(string)
}

pub async fn send_binary(ws: &mut Ws, data: &[u8]) -> TRes<()> {
    ws.send(Message::Binary(data.to_vec().into()))
        .await
        .map_err(string)
}

pub async fn recv_binary(ws: &mut Ws) -> TRes<Vec<u8>> {
    loop {
        let next = timeout(Duration::from_secs(3), ws.next())
            .await
            .map_err(|_| "timed out waiting for binary message".to_owned())?
            .ok_or_else(|| "websocket ended".to_owned())?
            .map_err(string)?;
        match next {
            Message::Binary(data) => return Ok(data.to_vec()),
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Close(frame) => return Err(format!("websocket closed: {frame:?}")),
            other => return Err(format!("unexpected websocket message: {other:?}")),
        }
    }
}

pub async fn recv(ws: &mut Ws) -> TRes<ServerMessage> {
    loop {
        let next = timeout(Duration::from_secs(3), ws.next())
            .await
            .map_err(|_| "timed out waiting for server message".to_owned())?
            .ok_or_else(|| "websocket ended".to_owned())?
            .map_err(string)?;
        match next {
            Message::Text(text) => {
                return ServerMessage::from_json(text.as_str()).map_err(string);
            }
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Close(frame) => return Err(format!("websocket closed: {frame:?}")),
            other => return Err(format!("unexpected websocket message: {other:?}")),
        }
    }
}

pub async fn recv_error(ws: &mut Ws) -> TRes<afds_protocol::ErrorCode> {
    match recv(ws).await? {
        ServerMessage::Error { code, .. } => Ok(code),
        other => Err(format!("expected error, got {other:?}")),
    }
}

pub async fn expect_closed(ws: &mut Ws) -> TRes<()> {
    for _ in 0..8 {
        match timeout(Duration::from_secs(2), ws.next()).await {
            // A revoked peer is deliberately disconnected at the transport
            // boundary; rustls may report missing close_notify as an I/O
            // error, which is still a closed connection.
            Ok(Some(Ok(Message::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => return Ok(()),
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
            other => return Err(format!("expected close or EOF, got {other:?}")),
        }
    }
    Err("connection did not close".into())
}

pub async fn connect_hello(
    harness: &Harness,
    material: &Material,
    identity: &str,
    role: afds_protocol::Role,
) -> TRes<Ws> {
    let mut ws = harness.connect("/v1/control", Some(material)).await?;
    hello(&mut ws, identity, role).await?;
    Ok(ws)
}

pub async fn pair(harness: &Harness) -> TRes<(Ws, Ws)> {
    use afds_protocol::{Capability, Role};
    let mut device = connect_hello(
        harness,
        &harness.pki.device_primary,
        "device-sim-01",
        Role::Device,
    )
    .await?;
    send(
        &mut device,
        &ClientMessage::DeviceReady {
            v: 1,
            capabilities: vec![Capability::SyntheticRelay],
        },
    )
    .await?;
    let mut client = connect_hello(
        harness,
        &harness.pki.client_primary,
        "client-sim-01",
        Role::Client,
    )
    .await?;
    wait_device_ready(&mut client, "device-sim-01").await?;
    Ok((device, client))
}

pub async fn wait_device_ready(client: &mut Ws, device_id: &str) -> TRes<()> {
    use afds_protocol::{Capability, ClientMessage, ServerMessage};
    for attempt in 0..100 {
        send(
            client,
            &ClientMessage::DeviceStatus {
                v: 1,
                request_id: format!("ready-wait-{attempt}"),
            },
        )
        .await?;
        match recv(client).await? {
            ServerMessage::DeviceStatus { devices, .. } => {
                if devices.iter().any(|device| {
                    device.device_id == device_id
                        && device.online
                        && device.capabilities.contains(&Capability::SyntheticRelay)
                }) {
                    return Ok(());
                }
            }
            other => return Err(format!("unexpected status while waiting: {other:?}")),
        }
        sleep(Duration::from_millis(20)).await;
    }
    Err(format!("device {device_id} did not become ready"))
}

pub async fn approve_session(device: &mut Ws, client: &mut Ws, request_id: &str) -> TRes<String> {
    approve_for(device, client, request_id, "device-sim-01", "client-sim-01").await
}

pub async fn approve_for(
    device: &mut Ws,
    client: &mut Ws,
    request_id: &str,
    target: &str,
    actor: &str,
) -> TRes<String> {
    use afds_protocol::{ClientMessage, Decision, Scope, ServerMessage};
    send(
        client,
        &ClientMessage::SessionRequest {
            v: 1,
            request_id: request_id.to_owned(),
            device_id: target.into(),
            scopes: vec![Scope::SyntheticRelay],
        },
    )
    .await?;
    let auth = match recv(client).await? {
        ServerMessage::SessionPending {
            request_id: got,
            authorization_id,
            ..
        } if got == request_id => authorization_id,
        other => return Err(format!("unexpected pending: {other:?}")),
    };
    match recv(device).await? {
        ServerMessage::SessionRequested {
            authorization_id,
            client_id,
            ..
        } if authorization_id == auth && client_id == actor => {}
        other => return Err(format!("unexpected requested: {other:?}")),
    }
    send(
        device,
        &ClientMessage::SessionDecide {
            v: 1,
            authorization_id: auth,
            decision: Decision::Approve,
        },
    )
    .await?;
    let session_id = match recv(client).await? {
        ServerMessage::SessionApproved { session, .. } => session.session_id,
        other => return Err(format!("unexpected client approval: {other:?}")),
    };
    match recv(device).await? {
        ServerMessage::SessionApproved { session, .. } if session.session_id == session_id => {}
        other => return Err(format!("unexpected device approval: {other:?}")),
    }
    Ok(session_id)
}

pub fn sha256_fingerprint(material: &Material) -> &str {
    &material.fingerprint
}
