use hcl::Body;
use url::Url;

use crate::config::HclReader;
use crate::errors::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsulConfig {
    pub address: Url,
    pub token: Option<String>,
    pub prefix: String,
}

impl ConsulConfig {
    const DEFAULT_ADDRESS: &'static str = "http://127.0.0.1:8500";
    const DEFAULT_PREFIX: &'static str = "wayfinder/";

    pub(crate) fn parse(body: &Body) -> Result<Self, ConfigError> {
        match HclReader::single_block(body, "consul")? {
            Some(b) => {
                HclReader::deny_unknown(b, "consul", &["address", "token", "prefix"], &[])?;
                let address = HclReader::opt_str(b, "address")?
                    .unwrap_or_else(|| Self::DEFAULT_ADDRESS.into());
                Ok(Self {
                    address: Self::parse_url(&address)?,
                    token: HclReader::opt_str(b, "token")?,
                    prefix: HclReader::opt_str(b, "prefix")?
                        .unwrap_or_else(|| Self::DEFAULT_PREFIX.into()),
                })
            }
            None => Ok(Self {
                address: Self::parse_url(Self::DEFAULT_ADDRESS)?,
                token: None,
                prefix: Self::DEFAULT_PREFIX.into(),
            }),
        }
    }

    fn parse_url(s: &str) -> Result<Url, ConfigError> {
        Url::parse(s).map_err(|e| ConfigError::Invalid(format!("consul address `{s}`: {e}")))
    }
}
