use std::path::PathBuf;

use hcl::Body;

use crate::config::HclReader;
use crate::errors::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsPaths {
    pub cert: PathBuf,
    pub key: PathBuf,
}

impl TlsPaths {
    pub(crate) fn parse(body: &Body) -> Result<Self, ConfigError> {
        let tls = HclReader::single_block(body, "tls")?
            .ok_or_else(|| ConfigError::Invalid("`tls` block is required".into()))?;
        HclReader::deny_unknown(tls, "tls", &["cert", "key"], &[])?;
        Ok(Self {
            cert: HclReader::req_str(tls, "cert")?.into(),
            key: HclReader::req_str(tls, "key")?.into(),
        })
    }
}
