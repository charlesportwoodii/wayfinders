use hcl::Body;

use crate::config::HclReader;
use crate::errors::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthConfig {
    pub username: String,
    pub password_hash: String,
}

impl AuthConfig {
    pub(crate) fn parse(body: &Body) -> Result<Self, ConfigError> {
        let auth = HclReader::single_block(body, "auth")?
            .ok_or_else(|| ConfigError::Invalid("`auth` block is required".into()))?;
        HclReader::deny_unknown(auth, "auth", &["username", "password_hash"], &[])?;
        Ok(Self {
            username: HclReader::req_str(auth, "username")?,
            password_hash: HclReader::req_str(auth, "password_hash")?,
        })
    }
}
