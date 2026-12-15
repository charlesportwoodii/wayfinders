use std::fmt;

use hcl::Body;

use crate::config::HclReader;
use crate::errors::ConfigError;

/// Cloudflare API access for DNS-01 TXT records.
#[derive(Clone, PartialEq, Eq)]
pub struct CloudflareConfig {
    pub api_token: String,
}

impl CloudflareConfig {
    pub(crate) fn parse(body: &Body) -> Result<Self, ConfigError> {
        HclReader::deny_unknown(body, "cloudflare", &["api_token"], &[])?;
        Ok(Self {
            api_token: HclReader::req_str(body, "api_token")?,
        })
    }
}

impl fmt::Debug for CloudflareConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudflareConfig")
            .field("api_token", &"<hidden>")
            .finish()
    }
}
