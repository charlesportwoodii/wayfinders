use hcl::Body;
use url::Url;

use super::CloudflareConfig;
use crate::config::HclReader;
use crate::errors::ConfigError;

/// Shared certificate issuance through ACME DNS-01. A node without it only uses the certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcmeConfig {
    pub domains: Vec<String>,
    pub email: String,
    pub directory: Url,
    pub cloudflare: CloudflareConfig,
}

impl AcmeConfig {
    pub const DEFAULT_DIRECTORY: &'static str = "https://acme-v02.api.letsencrypt.org/directory";

    pub(crate) fn parse(body: &Body) -> Result<Option<Self>, ConfigError> {
        let Some(b) = HclReader::single_block(body, "acme")? else {
            return Ok(None);
        };
        HclReader::deny_unknown(
            b,
            "acme",
            &["domains", "email", "directory"],
            &["cloudflare"],
        )?;
        let domains = HclReader::opt_str_list(b, "domains")?.unwrap_or_default();
        if domains.is_empty() {
            return Err(ConfigError::Invalid(
                "`domains` in acme needs at least one name".into(),
            ));
        }
        let directory =
            HclReader::opt_str(b, "directory")?.unwrap_or_else(|| Self::DEFAULT_DIRECTORY.into());
        let directory = Url::parse(&directory)
            .map_err(|e| ConfigError::Invalid(format!("acme directory `{directory}`: {e}")))?;
        let email = HclReader::req_str(b, "email")?;
        let cloudflare = HclReader::single_block(b, "cloudflare")?
            .ok_or_else(|| ConfigError::Invalid("`cloudflare` block is required in acme".into()))?;
        Ok(Some(Self {
            domains,
            email,
            directory,
            cloudflare: CloudflareConfig::parse(cloudflare)?,
        }))
    }
}
