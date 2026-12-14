#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("auth password_hash is not a valid argon2 hash: {0}")]
    BadHash(String),
    #[error("password hashing failed: {0}")]
    Hash(String),
    #[error("the system random source failed")]
    Random,
}
