use afds_nas::{
    Results,
    config::read_bounded,
    policy::{Policy, assert_private_key_file_permissions, fingerprint},
    registry::{Entry, LIMIT, Registry, State, now},
    security::provider,
};
use afds_protocol::{Role, validate_identity};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rcgen::{
    CertificateParams, CertificateSigningRequestParams, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, Issuer, KeyPair, KeyUsagePurpose,
};
use rustls::{
    RootCertStore, ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, UnixTime, pem::PemObject},
    server::{WebPkiClientVerifier, danger::ClientCertVerifier},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Semaphore,
};
use tokio_rustls::TlsAcceptor;

const DAY: u64 = 86400;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    host: String,
    server_name: String,
    port: u16,
    enroll_port: u16,
    listen: std::net::SocketAddr,
}
struct Service {
    dir: PathBuf,
    ledger: PathBuf,
    config: Config,
    verifier: Arc<dyn ClientCertVerifier>,
}
fn random(n: usize) -> Results<String> {
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).map_err(|_| "entropy unavailable")?;
    Ok(hex::encode(bytes))
}
fn pem(path: &Path) -> Results<String> {
    Ok(String::from_utf8(read_bounded(path, 65536)?)?)
}
fn private(path: &Path) -> Results<String> {
    assert_private_key_file_permissions(path)?;
    pem(path)
}
fn csr(pem: &str) -> Results<CertificateSigningRequestParams> {
    if pem.len() > 4096 {
        return Err("size".into());
    }
    let req = CertificateSigningRequestParams::from_pem(pem)?;
    if req.public_key.algorithm() != &rcgen::PKCS_ECDSA_P256_SHA256 {
        return Err("algorithm".into());
    }
    Ok(req)
}
impl Service {
    fn load() -> Results<Self> {
        let dir =
            PathBuf::from(env::var_os("AFDS_PKI_DIR").unwrap_or_else(|| "/etc/afds-pki".into()));
        let ledger = PathBuf::from(
            env::var_os("AFDS_REGISTRY")
                .unwrap_or_else(|| "/var/lib/afds-registry/registry.json".into()),
        );
        let config: Config =
            serde_json::from_slice(&read_bounded(&dir.join("issuer.json"), 8192)?)?;
        if config.port == 0 || config.enroll_port == 0 {
            return Err("port".into());
        }
        let mut roots = RootCertStore::empty();
        for der in CertificateDer::pem_slice_iter(pem(&dir.join("client-ca.pem"))?.as_bytes()) {
            roots.add(der?)?;
        }
        let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider())
            .allow_unauthenticated()
            .build()?;
        Ok(Self {
            dir,
            ledger,
            config,
            verifier,
        })
    }
    fn lock(&self) -> Results<File> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(self.ledger.with_extension("lock"))?;
        file.lock()?;
        Ok(file)
    }
    fn commit(&self, registry: &Registry) -> Results<()> {
        Policy::load_base(&self.dir.join("policy.json"))?.with_registry(registry)?;
        let bytes = serde_json::to_vec(registry)?;
        if bytes.len() > LIMIT {
            return Err("full".into());
        }
        let tmp = self.ledger.with_extension(random(12)?);
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        fs::rename(tmp, &self.ledger)?;
        File::open(self.ledger.parent().ok_or("path")?)?.sync_all()?;
        Ok(())
    }
    fn issue(&self, e: &mut Entry) -> Results<()> {
        let t = now();
        let mut req = csr(&e.csr)?;
        // Never sign requested names, SANs, extra EKUs or CA extensions.
        let mut params = CertificateParams::default();
        params.distinguished_name = DistinguishedName::new();
        params
            .distinguished_name
            .push(DnType::CommonName, &e.identity);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        let expiry = t + 90 * DAY;
        params.not_before = time::OffsetDateTime::from_unix_timestamp(t as i64 - 60)?;
        params.not_after = time::OffsetDateTime::from_unix_timestamp(expiry as i64)?;
        params.serial_number = Some(hex::decode(random(16)?)?.into());
        req.params = params;
        let ca = pem(&self.dir.join("issuer.pem"))?;
        let der = CertificateDer::from_pem_slice(ca.as_bytes())?;
        let (_, parsed) =
            x509_parser::parse_x509_certificate(der.as_ref()).map_err(|_| "issuer")?;
        if !parsed.is_ca()
            || parsed.issuer() == parsed.subject()
            || parsed
                .basic_constraints()?
                .and_then(|v| v.value.path_len_constraint)
                != Some(0)
            || parsed.validity().not_after.timestamp() < expiry as i64
        {
            return Err("issuer expiry".into());
        }
        let key = KeyPair::from_pem(&private(&self.dir.join("issuer.key"))?)?;
        let issuer = Issuer::from_ca_cert_pem(&ca, key)?;
        let leaf = req.signed_by(&issuer)?;
        self.verifier
            .verify_client_cert(leaf.der(), &[der], UnixTime::now())?;
        if e.active(t) {
            e.previous = Some((e.pin.clone(), e.expires.min(t + DAY)));
        }
        e.pin = fingerprint(leaf.der());
        e.chain = format!("{}\n{}", leaf.pem(), ca);
        e.expires = expiry;
        e.state = State::Issued;
        Ok(())
    }
    fn admin(&self, args: &[String]) -> Results<()> {
        let _lock = self.lock()?;
        let args = args.iter().map(String::as_str).collect::<Vec<_>>();
        if args == ["init"] && !self.ledger.try_exists()? {
            return self.commit(&Registry::default());
        }
        let mut db = Registry::load(&self.ledger)?;
        let at = now();
        // Reserve space for issuance and revocation. Discard only dead rows.
        if args.first() == Some(&"pair") {
            db.entries.retain(|e| e.reserved(at));
            if db.entries.len() >= 128 {
                return Err("full".into());
            }
        }
        match args.as_slice() {
            ["pair", "create", "--role", role, "--identity", identity] => {
                validate_identity(identity)?;
                let role = match *role {
                    "client" => Role::Client,
                    "device" => Role::Device,
                    _ => return Err("role".into()),
                };
                if Policy::load_base(&self.dir.join("policy.json"))?
                    .identity_role(identity)
                    .is_some()
                    || db
                        .entries
                        .iter()
                        .any(|e| e.identity == *identity && e.reserved(at))
                {
                    return Err("reserved".into());
                }
                let token = random(32)?;
                let id = random(16)?;
                let c = &self.config;
                let bundle = json!({"v":1,"id":id,"identity":identity,"role":role,"host":c.host,"port":c.port,
                    "server_name":c.server_name,"enroll_port":c.enroll_port,"ca":pem(&self.dir.join("server-ca.pem"))?,"token":token});
                db.entries.push(Entry {
                    id,
                    identity: identity.to_string(),
                    role,
                    token_hash: fingerprint(token.as_bytes()),
                    until: at + 600,
                    state: State::Invited,
                    csr: String::new(),
                    chain: String::new(),
                    pin: String::new(),
                    expires: 0,
                    previous: None,
                });
                self.commit(&db)?;
                println!("{}", STANDARD.encode(serde_json::to_vec(&bundle)?));
                Ok(())
            }
            ["cert", mode @ ("pending" | "list")] => {
                for e in &db.entries {
                    if *mode == "pending" && !(e.state == State::Pending && e.until > at) {
                        continue;
                    }
                    println!(
                        "{}",
                        json!({"id":e.id,"identity":e.identity,"role":e.role,
                        "state":e.state,"valid":e.reserved(at),"until":e.until,"expires":e.expires,
                        "csr_sha256":fingerprint(e.csr.as_bytes()),"pin":e.pin,"previous":e.previous})
                    );
                }
                Ok(())
            }
            ["cert", op, id] => {
                let e = db.entries.iter_mut().find(|e| e.id == *id).ok_or("id")?;
                match *op {
                    "approve" if e.state == State::Pending && e.until > at => {
                        self.issue(e)?;
                        e.until = at + 3600;
                    }
                    "reject" if matches!(e.state, State::Invited | State::Pending) => {
                        e.state = State::Rejected
                    }
                    "renew"
                        if e.active(at)
                            && !e.previous.as_ref().is_some_and(|(_, end)| *end > at) =>
                    {
                        self.issue(e)?
                    }
                    "revoke" if e.state == State::Issued => {
                        e.state = State::Revoked;
                        e.previous = None;
                    }
                    _ => return Err("state".into()),
                }
                self.commit(&db)
            }
            _ => Err("command".into()),
        }
    }
    fn exchange(&self, req: Request, peer: Option<String>) -> Results<Value> {
        let _lock = self.lock()?;
        let mut db = Registry::load(&self.ledger)?;
        let at = now();
        let mut changed = false;
        let e = db.entries.iter_mut().find(|e| e.id == req.id).ok_or("id")?;
        match req.op.as_str() {
            "request" if peer.is_none() && e.token_hash == fingerprint(req.token.as_bytes()) => {
                if e.state == State::Rejected {
                    return Ok(json!({"state":"rejected"}));
                }
                if e.until <= at {
                    return Ok(json!({"state":"expired"}));
                }
                if e.state == State::Invited {
                    csr(&req.csr)?;
                    e.csr = req.csr;
                    e.state = State::Pending;
                    e.until = at + 1800;
                    self.commit(&db)?;
                    return Ok(json!({"state":"pending"}));
                }
                if req.csr != e.csr {
                    return Err("bound".into());
                }
                if e.state == State::Pending {
                    return Ok(json!({"state":"pending"}));
                }
                if !e.active(at) {
                    return Err("inactive".into());
                }
            }
            "renew" if e.active(at) => {
                let pin = peer.ok_or("peer")?;
                if pin == e.pin {
                    if e.expires <= at + 30 * DAY {
                        self.issue(e)?;
                        changed = true;
                    }
                } else if !e
                    .previous
                    .as_ref()
                    .is_some_and(|(prev, end)| prev == &pin && *end > at)
                {
                    return Err("pin".into());
                }
            }
            _ => return Err("denied".into()),
        }
        let reply = json!({"state":"issued","identity":e.identity,"role":e.role,"chain":e.chain,
            "pin":e.pin,"expires":e.expires});
        if changed {
            self.commit(&db)?;
        }
        Ok(reply)
    }
    async fn serve(self) -> Results<()> {
        let chain = pem(&self.dir.join("server.pem"))?;
        let certs =
            CertificateDer::pem_slice_iter(chain.as_bytes()).collect::<Result<Vec<_>, _>>()?;
        let k = private(&self.dir.join("server.key"))?;
        let key = PrivateKeyDer::from_pem_slice(k.as_bytes())?;
        let mut tls = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(self.verifier.clone())
            .with_single_cert(certs, key)?;
        tls.send_tls13_tickets = 0;
        tls.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        let acceptor = TlsAcceptor::from(Arc::new(tls));
        let listener = TcpListener::bind(self.config.listen).await?;
        let service = Arc::new(self);
        let permits = Arc::new(Semaphore::new(16));
        loop {
            let permit = permits.clone().acquire_owned().await?;
            let (socket, _) = listener.accept().await?;
            let accept = acceptor.clone();
            let service = service.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let _ = tokio::time::timeout(Duration::from_secs(8), async move {
                    let mut stream = accept.accept(socket).await?;
                    let peer = stream
                        .get_ref()
                        .1
                        .peer_certificates()
                        .and_then(|c| c.first())
                        .map(|c| fingerprint(c));
                    let len = stream.read_u32().await?;
                    if len > 8192 {
                        return Err("size".into());
                    }
                    let mut bytes = vec![0; len as usize];
                    stream.read_exact(&mut bytes).await?;
                    let req = serde_json::from_slice(&bytes)?;
                    let result = tokio::task::spawn_blocking(move || service.exchange(req, peer))
                        .await?
                        .unwrap_or_else(|_| json!({"state":"denied"}));
                    let bytes = serde_json::to_vec(&result)?;
                    stream.write_u32(bytes.len() as u32).await?;
                    stream.write_all(&bytes).await?;
                    stream.shutdown().await?;
                    Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
                })
                .await;
            });
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    op: String,
    id: String,
    #[serde(default)]
    token: String,
    #[serde(default)]
    csr: String,
}
pub fn run() -> Results<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let service = Service::load()?;
    if args == ["serve"] {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?
            .block_on(service.serve())
    } else {
        service.admin(&args)
    }
}
