use argon2::{Argon2, PasswordHasher};
use subtle::ConstantTimeEq;

use crate::errors::AuthError;

pub struct Password;

impl Password {
    /// Argon2id hash of `password` as a PHC string, with a random salt.
    pub fn hash(password: &str) -> Result<String, AuthError> {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|h| h.to_string())
            .map_err(|e| AuthError::Hash(e.to_string()))
    }

    /// Constant-time string equality.
    pub fn constant_eq(a: &str, b: &str) -> bool {
        a.as_bytes().ct_eq(b.as_bytes()).into()
    }
}
