use std::net::SocketAddr;

use hcl::Block;

use super::ListenerKind;
use crate::config::HclReader;
use crate::errors::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenerConfig {
    pub addr: SocketAddr,
    pub kind: ListenerKind,
}

impl ListenerConfig {
    pub(crate) fn parse(block: &Block) -> Result<Self, ConfigError> {
        let label = match block.labels() {
            [l] => l.as_str(),
            _ => {
                return Err(ConfigError::Invalid(
                    "`listener` needs exactly one label, for example listener \"udp\"".into(),
                ));
            }
        };
        HclReader::deny_unknown(block.body(), "listener", &["addr"], &[])?;
        let kind = ListenerKind::from_label(label)?;
        let addr = HclReader::req_str(block.body(), "addr")?;
        let addr = addr
            .parse::<SocketAddr>()
            .map_err(|e| ConfigError::Invalid(format!("listener addr `{addr}`: {e}")))?;
        Ok(Self { addr, kind })
    }
}
