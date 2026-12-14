#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("local copy io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("local copy is damaged: {0}")]
    Bad(String),
}
