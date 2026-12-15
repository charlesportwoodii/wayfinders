//! The shared TLS certificate. One cert and key serve every encrypted listener. A new pair is
//! swapped in without a restart; until the first pair arrives, TLS handshakes fail.

mod cert_info;
mod current;
mod ring_provider;

use std::sync::Arc;

use arc_swap::ArcSwapOption;
use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::sign::CertifiedKey;

use crate::errors::TlsError;
use current::Current;

pub use cert_info::CertInfo;
pub use ring_provider::RingProvider;

pub struct CertStore {
    current: Arc<Current>,
    info: ArcSwapOption<CertInfo>,
}

impl CertStore {
    /// A store with no certificate.
    pub fn empty() -> Arc<CertStore> {
        Arc::new(CertStore {
            current: Arc::new(Current(ArcSwapOption::empty())),
            info: ArcSwapOption::empty(),
        })
    }

    /// Serve `cert` and `key` (PEM) from the next handshake on. On error the current pair stays.
    pub fn install_pem(&self, cert: &[u8], key: &[u8]) -> Result<CertInfo, TlsError> {
        let chain = CertificateDer::pem_slice_iter(cert)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| TlsError::Cert(e.to_string()))?;
        if chain.is_empty() {
            return Err(TlsError::Cert("no certificate found".into()));
        }
        let key = PrivateKeyDer::from_pem_slice(key).map_err(|e| TlsError::Key(e.to_string()))?;
        let info = CertInfo::parse(cert)?;
        let pair = CertifiedKey::from_der(chain, key, &RingProvider::provider())
            .map_err(TlsError::Pair)?;
        self.current.0.store(Some(Arc::new(pair)));
        self.info.store(Some(Arc::new(info.clone())));
        Ok(info)
    }

    /// What the store serves now; `None` before the first pair.
    pub fn info(&self) -> Option<CertInfo> {
        self.info.load_full().map(|i| (*i).clone())
    }

    /// A server config that reads the current cert on every handshake.
    pub fn server_config(&self, alpn: &[&[u8]]) -> Arc<ServerConfig> {
        let mut cfg = ServerConfig::builder_with_provider(Arc::new(RingProvider::provider()))
            .with_safe_default_protocol_versions()
            .expect("ring supports the default protocol versions")
            .with_no_client_auth()
            .with_cert_resolver(self.current.clone());
        cfg.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
        Arc::new(cfg)
    }
}
