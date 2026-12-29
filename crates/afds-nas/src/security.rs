use crate::{
    Results,
    config::{Config, read_bounded},
    policy::{Policy, assert_private_key_file_permissions},
};
use rustls::{
    RootCertStore, ServerConfig,
    crypto::CryptoProvider,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::WebPkiClientVerifier,
};
use std::sync::Arc;

const MAX_PEM_BYTES: usize = 1024 * 1024;

#[derive(Clone)]
pub struct Security {
    pub tls: Arc<ServerConfig>,
    pub policy: Arc<Policy>,
}

impl Security {
    pub fn load(config: &Config) -> Results<Self> {
        assert_private_key_file_permissions(&config.server_private_key)?;
        let cert_bytes = read_bounded(&config.server_certificate, MAX_PEM_BYTES)?;
        let certs = parse_certs(&cert_bytes)?;
        if certs.is_empty() {
            return Err("server certificate chain is empty".into());
        }
        let key_bytes = read_bounded(&config.server_private_key, MAX_PEM_BYTES)?;
        let key = parse_key(&key_bytes)?;
        let ca_bytes = read_bounded(&config.client_trust_anchors, MAX_PEM_BYTES)?;
        let mut roots = RootCertStore::empty();
        for cert in parse_certs(&ca_bytes)? {
            roots.add(cert)?;
        }
        if roots.is_empty() {
            return Err("client trust anchor set is empty".into());
        }

        let provider = provider();
        let verifier =
            WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone())
                .build()?;
        let mut tls = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(verifier)
            .with_single_cert(certs, key)?;
        // P1-D deliberately disables both 0-RTT and session resumption. Every
        // connection is a full TLS 1.3 mTLS handshake; no ticket can outlive
        // a process or bypass a later policy reload.
        tls.max_early_data_size = 0;
        tls.send_tls13_tickets = 0;
        tls.max_tls13_tickets = 0;
        tls.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        let policy = Arc::new(if std::env::var_os("AFDS_REGISTRY").is_some() {
            Policy::load_base(&config.identity_policy)?
        } else {
            Policy::load(&config.identity_policy)?
        });
        Ok(Self {
            tls: Arc::new(tls),
            policy,
        })
    }
}

fn parse_certs(bytes: &[u8]) -> Results<Vec<CertificateDer<'static>>> {
    let certs = CertificateDer::pem_slice_iter(bytes).collect::<Result<Vec<_>, _>>()?;
    Ok(certs)
}

fn parse_key(bytes: &[u8]) -> Results<PrivateKeyDer<'static>> {
    Ok(PrivateKeyDer::from_pem_slice(bytes)?)
}

/// The caller can only select a provider explicitly; TLS 1.2 is never enabled.
// rustls 0.23.48 deprecates the ring provider because it lacks post-quantum
// key exchange. The approved P1-D baseline is classical TLS 1.3 with a
// reviewed software provider; changing to aws-lc-rs needs its own build and
// dependency review.
#[allow(deprecated)]
pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_is_available_without_process_global_installation() {
        let p = provider();
        assert!(!p.cipher_suites.is_empty());
    }
}
