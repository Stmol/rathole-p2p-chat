//! Runtime networking adapters.
//!
//! The identity helpers translate between domain peer IDs and Iroh values;
//! [`chat`] owns the authenticated, framed chat transport and its lifecycle.

pub mod chat;
pub(crate) mod discovery;
pub mod identity;
pub(crate) mod nip05;

fn trusted_roots() -> rustls::RootCertStore {
    rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
}

/// Nostr and NIP-05 use the same TLS provider as the Iroh runtime.
/// A dedicated configuration avoids changing the process-wide provider.
fn tls_config(roots: rustls::RootCertStore) -> anyhow::Result<rustls::ClientConfig> {
    Ok(
        rustls::ClientConfig::builder_with_provider(iroh::tls::default_provider())
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}
