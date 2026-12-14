use super::ConsulError;

#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error(transparent)]
    Consul(#[from] ConsulError),
    #[error("{0}")]
    Bad(String),
}
