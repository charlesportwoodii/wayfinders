mod acme;
mod auth;
mod cloudflare;
mod consul;
mod listener;
mod listener_kind;
mod log;

pub use acme::AcmeConfig;
pub use auth::AuthConfig;
pub use cloudflare::CloudflareConfig;
pub use consul::ConsulConfig;
pub use listener::ListenerConfig;
pub use listener_kind::ListenerKind;
pub use log::LogConfig;

use std::path::{Path, PathBuf};

use super::HclReader;
use crate::errors::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeConfig {
    pub node_name: String,
    pub listeners: Vec<ListenerConfig>,
    pub acme: Option<AcmeConfig>,
    pub auth: AuthConfig,
    pub consul: ConsulConfig,
    pub data_dir: PathBuf,
    pub log: LogConfig,
}

impl NodeConfig {
    pub fn load(path: &Path) -> Result<NodeConfig, ConfigError> {
        let text = std::fs::read_to_string(path)?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<NodeConfig, ConfigError> {
        let body = HclReader::parse_body(text)?;
        HclReader::deny_unknown(
            &body,
            "node config",
            &["node_name", "data_dir"],
            &["listener", "acme", "auth", "consul", "log"],
        )?;

        let mut listeners = Vec::new();
        for block in body.blocks().filter(|b| b.identifier() == "listener") {
            listeners.push(ListenerConfig::parse(block)?);
        }

        let acme = AcmeConfig::parse(&body)?;
        let auth = AuthConfig::parse(&body)?;
        let consul = ConsulConfig::parse(&body)?;
        let log = LogConfig::parse(&body)?;

        Ok(NodeConfig {
            node_name: HclReader::req_str(&body, "node_name")?,
            listeners,
            acme,
            auth,
            consul,
            data_dir: HclReader::opt_str(&body, "data_dir")?
                .unwrap_or_else(|| "/var/lib/wayfinder".into())
                .into(),
            log,
        })
    }
}
