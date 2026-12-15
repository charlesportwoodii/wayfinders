use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("cannot read `{}`: {source}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("bad certificate: {0}")]
    Cert(String),
    #[error("bad key: {0}")]
    Key(String),
    #[error("certificate and key do not work together: {0}")]
    Pair(rustls::Error),
}
