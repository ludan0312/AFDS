#![forbid(unsafe_code)]
//! AFDS authenticated relay, identity policy and enrollment registry.

pub mod config;
pub mod log;
pub mod policy;
pub mod registry;
pub mod security;
#[cfg(unix)]
pub mod server;

pub type Results<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
