//! Test-only synthetic PKI. Never use these private keys outside local tests.
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, SanType, date_time_ymd,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub struct Material {
    pub cert: PathBuf,
    pub key: PathBuf,
    pub fingerprint: String,
}

pub struct SyntheticPki {
    pub dir: PathBuf,
    pub server: Material,
    pub server_ca: PathBuf,
    pub client_ca: PathBuf,
    pub device_primary: Material,
    pub device_rotated: Material,
    pub device_second: Material,
    pub client_primary: Material,
    pub client_rotated: Material,
    pub client_second: Material,
    pub untrusted_same_ca: Material,
    pub foreign_ca: Material,
}

#[derive(Clone, Copy)]
pub enum Role {
    Device,
    Client,
}

pub fn provision(dir: &Path) -> Result<SyntheticPki, Box<dyn std::error::Error>> {
    fs::create_dir_all(dir)?;
    let (server_ca_pem, server_issuer) = make_ca("AFDS Synthetic Server Root")?;
    let (client_ca_pem, client_issuer) = make_ca("AFDS Synthetic Client Root")?;
    let (_foreign_ca_pem, foreign_issuer) = make_ca("AFDS Synthetic Foreign Root")?;
    write_public(dir, "server-ca.pem", &server_ca_pem)?;
    write_public(dir, "client-ca.pem", &client_ca_pem)?;

    let server = issue(
        dir,
        "server",
        leaf_params("afds-nas synthetic server", Some("localhost"), true)?,
        &server_issuer,
    )?;
    let device_primary = issue(
        dir,
        "device-primary",
        leaf_params("device-sim-01", None, false)?,
        &client_issuer,
    )?;
    let device_rotated = issue(
        dir,
        "device-rotated",
        leaf_params("device-sim-01-rotated", None, false)?,
        &client_issuer,
    )?;
    let device_second = issue(
        dir,
        "device-second",
        leaf_params("device-sim-02", None, false)?,
        &client_issuer,
    )?;
    let client_primary = issue(
        dir,
        "client-primary",
        leaf_params("client-sim-01", None, false)?,
        &client_issuer,
    )?;
    let client_rotated = issue(
        dir,
        "client-rotated",
        leaf_params("client-sim-01-rotated", None, false)?,
        &client_issuer,
    )?;
    let client_second = issue(
        dir,
        "client-second",
        leaf_params("client-sim-02", None, false)?,
        &client_issuer,
    )?;
    let untrusted_same_ca = issue(
        dir,
        "untrusted-same-ca",
        leaf_params("not-in-policy", None, false)?,
        &client_issuer,
    )?;
    let foreign_ca = issue(
        dir,
        "foreign-ca",
        leaf_params("foreign-not-trusted", None, false)?,
        &foreign_issuer,
    )?;
    Ok(SyntheticPki {
        dir: dir.to_path_buf(),
        server,
        server_ca: dir.join("server-ca.pem"),
        client_ca: dir.join("client-ca.pem"),
        device_primary,
        device_rotated,
        device_second,
        client_primary,
        client_rotated,
        client_second,
        untrusted_same_ca,
        foreign_ca,
    })
}

impl SyntheticPki {
    pub fn policy_for(&self, entries: &[(&str, Role, &Material)]) -> serde_json::Value {
        let identities: Vec<_> = entries
            .iter()
            .map(|(id, role, material)| {
                serde_json::json!({
                    "id": id,
                    "role": match role { Role::Device => "device", Role::Client => "client" },
                    "certificates_sha256": [material.fingerprint]
                })
            })
            .collect();
        serde_json::json!({"schema_version":1,"identities":identities})
    }

    pub fn default_policy(&self) -> serde_json::Value {
        self.policy_for(&[
            ("device-sim-01", Role::Device, &self.device_primary),
            ("device-sim-02", Role::Device, &self.device_second),
            ("client-sim-01", Role::Client, &self.client_primary),
            ("client-sim-02", Role::Client, &self.client_second),
        ])
    }
}

fn make_ca(name: &str) -> Result<(String, Issuer<'static, KeyPair>), Box<dyn std::error::Error>> {
    let mut params = CertificateParams::default();
    params.distinguished_name.push(DnType::CommonName, name);
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    params.not_before = date_time_ymd(2025, 1, 1);
    params.not_after = date_time_ymd(2035, 1, 1);
    let key = KeyPair::generate()?;
    let cert = params.self_signed(&key)?;
    let pem = cert.pem();
    Ok((pem, Issuer::new(params, key)))
}

fn leaf_params(
    name: &str,
    dns_name: Option<&str>,
    server: bool,
) -> Result<CertificateParams, Box<dyn std::error::Error>> {
    let mut params =
        CertificateParams::new(dns_name.into_iter().map(str::to_owned).collect::<Vec<_>>())?;
    params.distinguished_name.push(DnType::CommonName, name);
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![if server {
        ExtendedKeyUsagePurpose::ServerAuth
    } else {
        ExtendedKeyUsagePurpose::ClientAuth
    }];
    if server {
        params
            .subject_alt_names
            .push(SanType::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    }
    params.not_before = date_time_ymd(2025, 1, 1);
    params.not_after = date_time_ymd(2035, 1, 1);
    Ok(params)
}

fn issue(
    dir: &Path,
    name: &str,
    params: CertificateParams,
    issuer: &Issuer<'static, KeyPair>,
) -> Result<Material, Box<dyn std::error::Error>> {
    let key = KeyPair::generate()?;
    let cert = params.signed_by(&key, issuer)?;
    let fingerprint = hex::encode(Sha256::digest(cert.der()));
    let cert_path = dir.join(format!("{name}.crt"));
    let key_path = dir.join(format!("{name}.key"));
    fs::write(&cert_path, cert.pem())?;
    fs::write(&key_path, key.serialize_pem())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&cert_path, fs::Permissions::from_mode(0o644))?;
        fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(Material {
        cert: cert_path,
        key: key_path,
        fingerprint,
    })
}

fn write_public(dir: &Path, name: &str, body: &str) -> std::io::Result<()> {
    let path = dir.join(name);
    fs::write(&path, body)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o644))?;
    }
    Ok(())
}
