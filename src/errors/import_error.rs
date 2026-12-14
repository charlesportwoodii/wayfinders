use std::path::PathBuf;

use super::WriteError;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("Corefile: {0}")]
    Syntax(String),
    #[error("import refused: {0}")]
    Refused(String),
    #[error(transparent)]
    Write(#[from] WriteError),
}
