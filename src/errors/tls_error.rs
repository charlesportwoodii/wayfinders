use std::path::PathBuf;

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
