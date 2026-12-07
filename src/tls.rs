//! The shared TLS certificate. One cert and key serve every encrypted listener; the files are
//! polled for changes and a new pair is swapped in without a restart.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use arc_swap::ArcSwap;
use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use tokio::task::JoinHandle;

use crate::config::node::TlsPaths;

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("cannot read `{}`: {source}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("bad certificate file `{}`: {message}", path.display())]
    Cert { path: PathBuf, message: String },
    #[error("bad key file `{}`: {message}", path.display())]
    Key { path: PathBuf, message: String },
    #[error("certificate and key do not work together: {0}")]
    Pair(rustls::Error),
}

/// Hands every new handshake the current certificate. Configs built from it never need a rebuild.
struct Current(ArcSwap<CertifiedKey>);

impl fmt::Debug for Current {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Current")
    }
}

impl ResolvesServerCert for Current {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.load_full())
    }
}

pub struct CertStore {
    paths: TlsPaths,
    current: Arc<Current>,
}

/// Modification times of the cert and key files; `None` when a file cannot be read.
type Stamp = (Option<SystemTime>, Option<SystemTime>);

impl CertStore {
    pub fn load(paths: &TlsPaths) -> Result<Arc<CertStore>, TlsError> {
        let key = read_pair(paths)?;
        Ok(Arc::new(CertStore {
            paths: paths.clone(),
            current: Arc::new(Current(ArcSwap::from_pointee(key))),
        }))
    }

    /// A server config that reads the current cert on every handshake.
    pub fn server_config(&self, alpn: &[&[u8]]) -> Arc<ServerConfig> {
        let mut cfg = ServerConfig::builder_with_provider(Arc::new(crate::ring_provider()))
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
        let store = Arc::downgrade(self);
        tokio::spawn(watch(store, interval))
    }

    async fn stamp(&self) -> Stamp {
        (mtime(&self.paths.cert).await, mtime(&self.paths.key).await)
    }

    fn reload(&self) -> Result<(), TlsError> {
        self.current.0.store(Arc::new(read_pair(&self.paths)?));
        Ok(())
    }
}

async fn mtime(path: &Path) -> Option<SystemTime> {
    tokio::fs::metadata(path).await.ok()?.modified().ok()
}

async fn watch(store: Weak<CertStore>, interval: Duration) {
    let Some(first) = store.upgrade() else { return };
    let mut seen = first.stamp().await;
    drop(first);
    let mut tick = tokio::time::interval(interval);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick.tick().await; // the first tick is immediate
    let mut failed: Option<Stamp> = None;
    loop {
        tick.tick().await;
        let Some(store) = store.upgrade() else { return };
        let now = store.stamp().await;
        if now == seen {
            continue;
        }
        match store.reload() {
            Ok(()) => {
                tracing::info!(cert = %store.paths.cert.display(), "reloaded TLS certificate");
                seen = now;
                failed = None;
            }
            Err(e) => {
                // Not recorded in `seen`, so a coarse file clock cannot hide the fixed file.
                if failed != Some(now) {
                    tracing::warn!(error = %e, "keeping the old TLS certificate");
                    failed = Some(now);
                }
            }
        }
    }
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

    CertifiedKey::from_der(chain, key, &crate::ring_provider()).map_err(TlsError::Pair)
}
