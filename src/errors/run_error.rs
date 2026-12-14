use super::{AuthError, ServerError, TlsError};

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("cannot start the web login: {0}")]
    Auth(#[from] AuthError),
    #[error("cannot load the TLS certificate: {0}")]
    Tls(#[from] TlsError),
    #[error("cannot start a listener: {0}")]
    Listener(#[from] ServerError),
    #[error("cannot start the signal handler: {0}")]
    Signal(std::io::Error),
    #[error("a part of the node stopped: {0}")]
    Fatal(String),
}
