/// The `ring` rustls provider, and its installation as the process default.
pub struct RingProvider;

impl RingProvider {
    /// The `ring` rustls provider. `rustls` marks the constructor deprecated (no post-quantum
    /// groups); the project rule is ring only, so the warning is silenced here, once.
    #[allow(deprecated)]
    pub(crate) fn provider() -> rustls::crypto::CryptoProvider {
        rustls::crypto::ring::default_provider()
    }

    /// Install `ring` as the process-wide rustls crypto provider. Safe to call more than once.
    pub fn install() {
        // Err means a provider is already installed, which is what we want.
        let _ = Self::provider().install_default();
    }
}
