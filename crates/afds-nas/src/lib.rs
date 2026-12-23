#![forbid(unsafe_code)]
//! AFDS NAS local foundation (P1-D).
//!
//! The only implemented data permission is an opaque synthetic relay used for
//! local testing. Real device capture and UI actions are not present.

pub mod config;
pub mod log;
pub mod policy;
pub mod security;
#[cfg(unix)]
pub mod server;

pub type Results<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
