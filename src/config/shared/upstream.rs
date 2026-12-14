use std::net::SocketAddr;

use hcl::{Block, Body};

use super::Protocol;
use crate::config::HclReader;
use crate::errors::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    pub addr: SocketAddr,
    pub protocol: Protocol,
    pub tls_name: Option<String>,
}

impl Upstream {
    pub(crate) fn parse_upstreams(body: &Body) -> Result<Vec<Upstream>, ConfigError> {
        body.blocks()
            .filter(|b| b.identifier() == "upstream")
            .map(|b| {
                let b = b.body();
                let addr = HclReader::req_str(b, "address")?;
                let addr = addr
                    .parse::<SocketAddr>()
                    .map_err(|e| ConfigError::Invalid(format!("upstream address `{addr}`: {e}")))?;
                let protocol = match HclReader::opt_str(b, "protocol")? {
                    Some(p) => Protocol::parse(&p)?,
                    None => Protocol::Udp,
                };
                Ok(Upstream {
                    addr,
                    protocol,
                    tls_name: HclReader::opt_str(b, "tls_name")?,
                })
            })
            .collect()
    }

    pub(crate) fn upstream_block(&self) -> Block {
        let mut b = Block::builder("upstream")
            .add_attribute(("address", self.addr.to_string()))
            .add_attribute(("protocol", self.protocol.as_str()));
        if let Some(n) = &self.tls_name {
            b = b.add_attribute(("tls_name", n.as_str()));
        }
        b.build()
    }
}
