use super::{ConsulError, TlsError};

#[derive(Debug, thiserror::Error)]
pub enum AcmeError {
    #[error("consul: {0}")]
    Consul(#[from] ConsulError),
    #[error("cloudflare: {0}")]
    Cloudflare(String),
    #[error("propagation: {0}")]
    Propagation(String),
    #[error("acme order: {0}")]
    Order(String),
    #[error("issued certificate is not usable: {0}")]
    Issued(#[from] TlsError),
    #[error("lost the renewal lock before the write")]
    LockLost,
}
