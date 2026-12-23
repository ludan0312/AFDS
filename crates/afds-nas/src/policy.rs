use crate::Results;
use afds_protocol::{Role, validate_identity};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path};

use crate::config::read_bounded;

const SCHEMA_VERSION: u16 = 1;
const MAX_POLICY_BYTES: usize = 1024 * 1024;
const MAX_IDENTITIES: usize = 128;
const MAX_CERTIFICATES_PER_IDENTITY: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub id: String,
    pub role: Role,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFile {
    schema_version: u16,
    identities: Vec<IdentityEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityEntry {
    id: String,
    role: Role,
    certificates_sha256: Vec<String>,
}

/// Explicit leaf-certificate allowlist. Removing a pin revokes that
/// certificate without changing the CA or any caller-supplied identifier.
#[derive(Debug, Clone)]
pub struct Policy {
    pins: HashMap<[u8; 32], Principal>,
    identity_roles: HashMap<String, Role>,
}

impl Policy {
    pub fn load(path: &Path) -> Results<Self> {
        let bytes = read_bounded(path, MAX_POLICY_BYTES)?;
        Self::parse(&bytes)
    }

    pub fn parse(bytes: &[u8]) -> Results<Self> {
        let file: PolicyFile = serde_json::from_slice(bytes)?;
        if file.schema_version != SCHEMA_VERSION
            || file.identities.is_empty()
            || file.identities.len() > MAX_IDENTITIES
        {
            return Err("invalid identity policy".into());
        }
        let mut pins = HashMap::new();
        let mut identity_roles = HashMap::new();
        for entry in file.identities {
            validate_identity(&entry.id)?;
            if identity_roles
                .insert(entry.id.clone(), entry.role.clone())
                .is_some()
            {
                return Err("duplicate identity".into());
            }
            if entry.certificates_sha256.is_empty()
                || entry.certificates_sha256.len() > MAX_CERTIFICATES_PER_IDENTITY
            {
                return Err("invalid certificate pin count".into());
            }
            let principal = Principal {
                id: entry.id,
                role: entry.role,
            };
            for pin in entry.certificates_sha256 {
                let digest = parse_fingerprint(&pin)?;
                if pins.insert(digest, principal.clone()).is_some() {
                    return Err("duplicate certificate pin".into());
                }
            }
        }
        Ok(Self {
            pins,
            identity_roles,
        })
    }

    pub fn principal_for_leaf(&self, leaf_der: &[u8]) -> Option<&Principal> {
        let digest: [u8; 32] = Sha256::digest(leaf_der).into();
        self.pins.get(&digest)
    }

    pub fn allows_pin(&self, principal: &Principal, leaf_der: &[u8]) -> bool {
        self.principal_for_leaf(leaf_der) == Some(principal)
    }

    pub fn identity_role(&self, id: &str) -> Option<&Role> {
        self.identity_roles.get(id)
    }

    pub fn device_ids(&self) -> impl Iterator<Item = &str> {
        self.identity_roles
            .iter()
            .filter(|(_, role)| **role == Role::Device)
            .map(|(id, _)| id.as_str())
    }
}

pub fn fingerprint(leaf_der: &[u8]) -> String {
    hex::encode(Sha256::digest(leaf_der))
}

fn parse_fingerprint(value: &str) -> Results<[u8; 32]> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("invalid certificate fingerprint".into());
    }
    let bytes = hex::decode(value)?;
    bytes
        .try_into()
        .map_err(|_| "invalid certificate fingerprint".into())
}

pub fn assert_policy_file_permissions(path: &Path) -> Results<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)?.permissions().mode() & 0o777;
        if mode != 0o600 && mode != 0o400 && mode != 0o440 {
            return Err("identity policy permissions are too broad".into());
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub fn assert_private_key_file_permissions(path: &Path) -> Results<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)?.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err("private key permissions are too broad".into());
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_lookup_is_digest_and_role_bound() {
        let leaf = b"synthetic leaf certificate bytes";
        let digest = fingerprint(leaf);
        let doc = format!(
            r#"{{"schema_version":1,"identities":[{{"id":"device-1","role":"device","certificates_sha256":["{digest}"]}}]}}"#
        );
        let policy = Policy::parse(doc.as_bytes()).unwrap();
        let principal = policy.principal_for_leaf(leaf).unwrap();
        assert_eq!(principal.id, "device-1");
        assert_eq!(principal.role, Role::Device);
        assert!(policy.allows_pin(principal, leaf));
        assert!(policy.principal_for_leaf(b"other").is_none());
        assert_eq!(policy.device_ids().collect::<Vec<_>>(), ["device-1"]);
    }

    #[test]
    fn rejects_duplicate_and_malformed_pins_or_identities() {
        let digest = "a".repeat(64);
        for doc in [
            format!(
                r#"{{"schema_version":2,"identities":[{{"id":"device-1","role":"device","certificates_sha256":["{digest}"]}}]}}"#
            ),
            r#"{"schema_version":1,"identities":[]}"#.to_owned(),
            format!(
                r#"{{"schema_version":1,"identities":[{{"id":"Device-1","role":"device","certificates_sha256":["{digest}"]}}]}}"#
            ),
            r#"{"schema_version":1,"identities":[{"id":"device-1","role":"device","certificates_sha256":[]}]}"#.to_owned(),
            format!(
                r#"{{"schema_version":1,"identities":[{{"id":"device-1","role":"device","certificates_sha256":["{}"]}}]}}"#,
                "A".repeat(64)
            ),
            format!(
                r#"{{"schema_version":1,"identities":[{{"id":"device-1","role":"device","certificates_sha256":["{digest}"]}},{{"id":"client-1","role":"client","certificates_sha256":["{digest}"]}}]}}"#
            ),
            format!(
                r#"{{"schema_version":1,"identities":[{{"id":"device-1","role":"device","certificates_sha256":["{digest}"]}},{{"id":"device-1","role":"client","certificates_sha256":["{}"]}}]}}"#,
                "b".repeat(64)
            ),
        ] {
            assert!(Policy::parse(doc.as_bytes()).is_err(), "{doc}");
        }
    }
}
