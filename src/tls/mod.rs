//! The shared TLS certificate. One cert and key serve every encrypted listener; the files are
//! polled for changes and a new pair is swapped in without a restart.

mod cert_watcher;
mod current;
mod ring_provider;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use arc_swap::ArcSwap;
use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::sign::CertifiedKey;
use tokio::task::JoinHandle;

use crate::config::TlsPaths;
use crate::errors::TlsError;
use cert_watcher::CertWatcher;
use current::Current;

pub use ring_provider::RingProvider;

pub struct CertStore {
    paths: TlsPaths,
    current: Arc<Current>,
}

/// Modification times of the cert and key files; `None` when a file cannot be read.
type Stamp = (Option<SystemTime>, Option<SystemTime>);

impl CertStore {
    pub fn load(paths: &TlsPaths) -> Result<Arc<CertStore>, TlsError> {
        let key = Self::read_pair(paths)?;
        Ok(Arc::new(CertStore {
            paths: paths.clone(),
            current: Arc::new(Current(ArcSwap::from_pointee(key))),
        }))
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

    /// Check the files every `interval`. A pair that fails to load leaves the old cert in
    /// place; the next change to either file is tried again. Ends when the store is dropped.
    pub fn spawn_watch(self: &Arc<Self>, interval: Duration) -> JoinHandle<()> {
        let seen = self.stamp_now();
        let store = Arc::downgrade(self);
        tokio::spawn(CertWatcher::new(store, interval, seen).run())
    }

    /// The stamp read synchronously, so a watcher's baseline predates any later write.
    fn stamp_now(&self) -> Stamp {
        let read = |p: &Path| std::fs::metadata(p).ok()?.modified().ok();
        (read(&self.paths.cert), read(&self.paths.key))
    }

    async fn stamp(&self) -> Stamp {
        (
            Self::mtime(&self.paths.cert).await,
            Self::mtime(&self.paths.key).await,
        )
    }

    async fn mtime(path: &Path) -> Option<SystemTime> {
        tokio::fs::metadata(path).await.ok()?.modified().ok()
    }

    fn reload(&self) -> Result<(), TlsError> {
        self.current
            .0
            .store(Arc::new(Self::read_pair(&self.paths)?));
        Ok(())
    }

    fn read_pair(paths: &TlsPaths) -> Result<CertifiedKey, TlsError> {
        let cert_pem = std::fs::read(&paths.cert).map_err(|source| TlsError::Read {
            path: paths.cert.clone(),
            source,
        })?;
        let key_pem = std::fs::read(&paths.key).map_err(|source| TlsError::Read {
            path: paths.key.clone(),
            source,
        })?;

        let chain = CertificateDer::pem_slice_iter(&cert_pem)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| TlsError::Cert {
                path: paths.cert.clone(),
                message: e.to_string(),
            })?;
        if chain.is_empty() {
            return Err(TlsError::Cert {
                path: paths.cert.clone(),
                message: "no certificate found".into(),
            });
        }
        let key = PrivateKeyDer::from_pem_slice(&key_pem).map_err(|e| TlsError::Key {
            path: paths.key.clone(),
            message: e.to_string(),
        })?;

        CertifiedKey::from_der(chain, key, &RingProvider::provider()).map_err(TlsError::Pair)
    }
}
