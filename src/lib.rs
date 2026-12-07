pub mod compare;
pub mod config;
pub mod consul;
pub mod dns;
pub mod http;
pub mod import;
pub mod overrides;
pub mod run;
pub mod store;
pub mod tls;
pub mod validate;
pub mod zone;

/// The `ring` rustls provider. `rustls` marks the constructor deprecated (no post-quantum
/// groups); the project rule is ring only, so the warning is silenced here, once.
#[allow(deprecated)]
pub(crate) fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Install `ring` as the process-wide rustls crypto provider. Safe to call more than once.
pub fn install_crypto_provider() {
    // Err means a provider is already installed, which is what we want.
    let _ = ring_provider().install_default();
}
