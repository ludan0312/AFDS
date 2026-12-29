//! Single atomic enrollment ledger. Never contains private keys or raw invitations.
use crate::{Results, config::read_bounded};
use afds_protocol::Role;
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub const LIMIT: usize = 4 * 1024 * 1024;
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    pub entries: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub identity: String,
    pub role: Role,
    pub token_hash: String,
    pub until: u64,
    pub state: State,
    pub csr: String,
    pub chain: String,
    pub pin: String,
    pub expires: u64,
    pub previous: Option<(String, u64)>,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Invited,
    Pending,
    Issued,
    Rejected,
    Revoked,
}

impl Entry {
    pub fn active(&self, at: u64) -> bool {
        self.state == State::Issued && self.expires > at
    }
    pub fn reserved(&self, at: u64) -> bool {
        self.active(at)
            || (matches!(self.state, State::Invited | State::Pending) && self.until > at)
    }
}

impl Registry {
    pub fn load(path: &Path) -> Results<Self> {
        crate::policy::assert_private_key_file_permissions(path)?;
        Ok(serde_json::from_slice(&read_bounded(path, LIMIT)?)?)
    }
}
