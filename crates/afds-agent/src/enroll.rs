//! Device enrollment. Private key and invitation never go to the relay.
use super::*;
use crate::local::{check, verify};
use base64::engine::general_purpose::STANDARD;
use rcgen::{CertificateParams, KeyPair};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    os::unix::fs::DirBuilderExt,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    v: u8,
    id: String,
    identity: String,
    role: Role,
    host: String,
    port: u16,
    server_name: String,
    enroll_port: u16,
    ca: String,
    token: String,
    #[serde(default)]
    csr: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    expires: u64,
    #[serde(default)]
    pin: String,
}
#[derive(Deserialize)]
struct Reply {
    state: String,
    identity: Option<String>,
    role: Option<Role>,
    chain: Option<String>,
    pin: Option<String>,
    expires: Option<u64>,
}
fn clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn save(path: &Path, data: &[u8]) -> Result<()> {
    if path.try_exists()? {
        verify_private_file(path)?;
    }
    let temp = path.with_extension("stage");
    if temp.try_exists()? {
        verify_private_file(&temp)?;
        fs::remove_file(&temp)?;
    }
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .mode(0o600)
        .write(true)
        .open(&temp)?;
    file.write_all(data)?;
    file.sync_all()?;
    fs::rename(&temp, path)?;
    verify_private_file(path)?;
    fs::File::open(path.parent().ok_or("path")?)?.sync_all()?;
    Ok(())
}
fn load(dir: &Path, name: &str) -> Result<Profile> {
    verify(dir, 0o40700)?;
    let path = dir.join(name);
    verify_private_file(&path)?;
    Ok(serde_json::from_slice(&read_file(&path)?)?)
}
fn prepare(dir: &Path) -> Result<()> {
    check(!dir.join("config.json").try_exists()? && !dir.join("pending.json").try_exists()?)?;
    let mut input = String::new();
    std::io::stdin().take(16385).read_to_string(&mut input)?;
    check(input.len() <= 16384)?;
    let mut p: Profile = serde_json::from_slice(&STANDARD.decode(input.trim())?)?;
    check(
        p.v == 1
            && p.role == Role::Device
            && is_lower_hex(&p.token, 64)
            && is_lower_hex(&p.id, 32)
            && valid_hostname(&p.host)
            && valid_server_name(&p.server_name)
            && p.port > 0
            && p.enroll_port > 0
            && afds_protocol::validate_identity(&p.identity).is_ok()
            && p.ca.len() < 8192,
    )?;
    let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    p.key = key.serialize_pem();
    p.csr = CertificateParams::default()
        .serialize_request(&key)?
        .pem()?
        .replace("\r\n", "\n");
    save(&dir.join("pending.json"), &serde_json::to_vec(&p)?)
}
async fn exchange(p: &Profile, dir: &Path, renew: bool) -> Result<Reply> {
    let mut roots = RootCertStore::empty();
    for der in CertificateDer::pem_slice_iter(p.ca.as_bytes()) {
        roots.add(der?)?;
    }
    let builder = ClientConfig::builder_with_provider(crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots);
    let (tls, body) = if renew {
        let config = load_config(dir)?;
        check(config.identity == p.identity)?;
        (load_tls(dir, &config)?, json!({"op":"renew","id":p.id}))
    } else {
        (
            Arc::new(builder.with_no_client_auth()),
            json!({"op":"request","id":p.id,"csr":p.csr,"token":p.token}),
        )
    };
    let tcp = dial(&p.host, p.enroll_port, false).await?;
    let mut s = TlsConnector::from(tls)
        .connect(ServerName::try_from(p.server_name.clone())?, tcp)
        .await?;
    let data = serde_json::to_vec(&body)?;
    s.write_u32(data.len() as u32).await?;
    s.write_all(&data).await?;
    s.flush().await?;
    let n = s.read_u32().await?;
    check(n <= 16384)?;
    let mut reply = vec![0; n as usize];
    s.read_exact(&mut reply).await?;
    Ok(serde_json::from_slice(&reply)?)
}
async fn process(dir: &Path, cmd: &str) -> Result<Value> {
    let lock_path = dir.join("cert.lock");
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .mode(0o600)
        .write(true)
        .open(&lock_path)?;
    verify_private_file(&lock_path)?;
    crate::local::lock_exclusive(&lock)?;
    if cmd == "cert-cancel" {
        check(!dir.join("config.json").try_exists()?)?;
        let path = dir.join("pending.json");
        verify_private_file(&path)?;
        fs::remove_file(path)?;
        return Ok(json!({"state":"cancelled"}));
    }
    if cmd == "cert-request" {
        prepare(dir)?;
    }
    let renew = matches!(cmd, "cert-renew" | "cert-auto");
    let managed = dir.join("managed.json").try_exists()? && dir.join("config.json").try_exists()?;
    if cmd == "cert-status" && managed {
        let p = load(dir, "managed.json")?;
        return Ok(
            json!({"state":if p.expires>clock(){"installed"}else{"expired"},"identity":p.identity,"expires":p.expires,"pin":p.pin}),
        );
    }
    if !renew && !dir.join("pending.json").try_exists()? {
        return Ok(
            json!({"state":if dir.join("config.json").try_exists()?{"external"}else{"empty"}}),
        );
    }
    let mut p = load(
        dir,
        if renew {
            "managed.json"
        } else {
            "pending.json"
        },
    )?;
    let digest = hex::encode(Sha256::digest(p.csr.as_bytes()));
    if cmd == "cert-status" || cmd == "cert-request" {
        return Ok(json!({"state":"prepared","csr_sha256":digest,"identity":p.identity}));
    }

    let reply = timeout(Duration::from_secs(15), exchange(&p, dir, renew)).await??;
    match reply.state.as_str() {
        "pending" => return Ok(json!({"state":"pending","csr_sha256":digest})),
        "rejected" | "expired" if !renew => {
            fs::remove_file(dir.join("pending.json"))?;
            return Ok(json!({"state":reply.state}));
        }
        "issued" => {}
        _ => return Ok(json!({"state":"denied"})),
    }
    check(reply.role == Some(Role::Device) && reply.identity.as_ref() == Some(&p.identity))?;
    let chain = reply.chain.ok_or("chain")?;
    let ders = CertificateDer::pem_slice_iter(chain.as_bytes())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let pin = hex::encode(Sha256::digest(ders.first().ok_or("leaf")?));
    check(reply.pin.as_ref() == Some(&pin))?;
    let keypath = dir.join("managed.key");
    let key = if renew {
        verify_private_file(&keypath)?;
        read_file(&keypath)?
    } else {
        p.key.as_bytes().to_vec()
    };
    // Verify the returned leaf matches this local key before publishing any configuration.
    let signing = crypto_provider()
        .key_provider
        .load_private_key(PrivateKeyDer::from_pem_slice(&key)?)?;
    rustls::sign::CertifiedKey::new(ders, signing).keys_match()?;
    p.expires = reply.expires.ok_or("expiry")?;
    check(p.expires > clock())?;
    if renew && p.pin == pin {
        return Ok(
            json!({"state":"installed","identity":p.identity,"expires":p.expires,"pin":p.pin}),
        );
    }
    p.pin = pin;
    if !renew {
        check(!dir.join("config.json").try_exists()?)?;
        save(&keypath, &key)?;
        save(&dir.join("managed-ca.pem"), p.ca.as_bytes())?;
    }
    save(&dir.join("managed-chain.pem"), chain.as_bytes())?;
    p.key.clear();
    p.csr.clear();
    p.token.clear();
    save(&dir.join("managed.json"), &serde_json::to_vec(&p)?)?;
    if !renew {
        let config = json!({"schema_version":1,"host":p.host,"port":p.port,"server_name":p.server_name,
            "identity":p.identity,"auto_connect":true,"auto_approve_synthetic":true,"auto_approve_real":true,
            "server_ca":"managed-ca.pem","client_certificate":"managed-chain.pem","client_private_key":"managed.key",
            "reconnect":{"enabled":true,"max_attempts":8}});
        save(&dir.join("config.json"), &serde_json::to_vec(&config)?)?;
        fs::remove_file(dir.join("pending.json"))?;
    }
    Ok(json!({"state":"installed","identity":p.identity,"expires":p.expires,"pin":p.pin}))
}

pub(super) async fn maintain(dir: PathBuf) {
    if !dir.join("managed.json").exists() {
        return;
    }
    loop {
        let _ = process(&dir, "cert-auto").await;
        tokio::time::sleep(Duration::from_secs(21600)).await;
    }
}
pub(crate) fn cli(base: &Path, cmd: &str) -> io::Result<()> {
    verify(base, 0o40700)?;
    let dir = base.join("network");
    if !dir.try_exists()? {
        if cmd == "cert-status" {
            println!("{{\"state\":\"empty\"}}");
            return Ok(());
        }
        check(cmd == "cert-request")?;
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
    }
    verify(&dir, 0o40700)?;
    let value = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(process(&dir, cmd))
        .map_err(|_| io::Error::other("enrollment"))?;
    println!("{value}");
    Ok(())
}
