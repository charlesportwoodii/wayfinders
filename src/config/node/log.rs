use hcl::Body;

use crate::config::HclReader;
use crate::errors::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogConfig {
    pub level: String,
    pub query_log: bool,
}

impl LogConfig {
    pub(crate) fn parse(body: &Body) -> Result<Self, ConfigError> {
        match HclReader::single_block(body, "log")? {
            Some(b) => {
                HclReader::deny_unknown(b, "log", &["level", "query_log"], &[])?;
                Ok(Self {
                    level: HclReader::opt_str(b, "level")?.unwrap_or_else(|| "info".into()),
                    query_log: HclReader::opt_bool(b, "query_log")?.unwrap_or(false),
                })
            }
            None => Ok(Self {
                level: "info".into(),
                query_log: false,
            }),
        }
    }
}
