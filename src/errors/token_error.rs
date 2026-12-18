use super::ConsulError;

#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error(transparent)]
    Consul(#[from] ConsulError),
    #[error("the system random source failed")]
    Random,
    #[error("no token with id {0}")]
    UnknownId(String),
    #[error("{0}")]
    Invalid(String),
    #[error("the token changed while it was being written")]
    Conflict,
}
