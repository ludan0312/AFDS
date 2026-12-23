use crate::Results;
use serde::Deserialize;
use std::{
    fs::File,
    io::Read,
    net::SocketAddr,
    path::{Path, PathBuf},
};

pub const CONFIG_SCHEMA_VERSION: u16 = 1;
pub const MAX_CONFIG_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub schema_version: u16,
    pub listen: String,
    pub server_certificate: PathBuf,
    pub server_private_key: PathBuf,
    pub client_trust_anchors: PathBuf,
    pub identity_policy: PathBuf,
    pub log_directory: PathBuf,
}

#[derive(Debug, Clone)]
pub struct LoadedConfig {
    pub raw: Config,
    pub listen: SocketAddr,
}

impl Config {
    pub fn load(path: &Path) -> Results<LoadedConfig> {
        let bytes = read_bounded(path, MAX_CONFIG_BYTES)?;
        let raw: Self = serde_json::from_slice(&bytes)?;
        let listen: SocketAddr = raw.listen.parse().map_err(|_| "invalid listen address")?;
        if raw.schema_version != CONFIG_SCHEMA_VERSION || listen.port() == 0 {
            return Err("unsupported config schema or port".into());
        }
        for value in [
            &raw.server_certificate,
            &raw.server_private_key,
            &raw.client_trust_anchors,
            &raw.identity_policy,
            &raw.log_directory,
        ] {
            if !value.is_absolute() {
                return Err("config paths must be absolute".into());
            }
        }
        Ok(LoadedConfig { raw, listen })
    }
}

pub fn read_bounded(path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    let file = File::open(path)?;
    if file.metadata()?.len() > limit as u64 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut data = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut data)?;
    if data.len() > limit {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn base() -> &'static str {
        if cfg!(windows) {
            "C:/afds-test"
        } else {
            "/tmp/afds"
        }
    }

    fn doc() -> serde_json::Value {
        serde_json::json!({
            "schema_version": 1,
            "listen": "127.0.0.1:49157",
            "server_certificate": format!("{}/server.crt", base()),
            "server_private_key": format!("{}/server.key", base()),
            "client_trust_anchors": format!("{}/client-ca.pem", base()),
            "identity_policy": format!("{}/policy.json", base()),
            "log_directory": format!("{}/logs", base())
        })
    }

    fn load(value: &serde_json::Value) -> Results<LoadedConfig> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("config.json");
        fs::write(&path, serde_json::to_vec(value)?)?;
        Config::load(&path)
    }

    #[test]
    fn accepts_strict_valid_document() {
        let loaded = load(&doc()).unwrap();
        assert_eq!(loaded.listen.port(), 49157);
        assert_eq!(loaded.raw.schema_version, 1);
    }

    #[test]
    fn rejects_unknown_missing_wrong_types_and_relative_paths() {
        let mut extra = doc();
        extra["password"] = "not accepted".into();
        assert!(load(&extra).is_err());
        let mut missing = doc();
        missing.as_object_mut().unwrap().remove("identity_policy");
        assert!(load(&missing).is_err());
        let mut bad_type = doc();
        bad_type["schema_version"] = true.into();
        assert!(load(&bad_type).is_err());
        let mut bad_port = doc();
        bad_port["listen"] = "127.0.0.1:0".into();
        assert!(load(&bad_port).is_err());
        let mut relative = doc();
        relative["log_directory"] = "logs".into();
        assert!(load(&relative).is_err());
        let mut wrong = doc();
        wrong["schema_version"] = 2.into();
        assert!(load(&wrong).is_err());
    }
}
