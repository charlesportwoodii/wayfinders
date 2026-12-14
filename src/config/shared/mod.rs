mod cache;
mod forward_zone;
mod protocol;
mod upstream;

pub use cache::CacheConfig;
pub use forward_zone::ForwardZone;
pub use protocol::Protocol;
pub use upstream::Upstream;

use hcl::{Block, Body};

use super::HclReader;
use crate::errors::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedConfig {
    pub forwards: Vec<ForwardZone>,
    pub default_upstreams: Vec<Upstream>,
    pub cache: CacheConfig,
}

impl SharedConfig {
    pub fn parse(text: &str) -> Result<SharedConfig, ConfigError> {
        let body = HclReader::parse_body(text)?;

        let mut forwards = Vec::new();
        for block in body.blocks().filter(|b| b.identifier() == "forward") {
            forwards.push(ForwardZone::parse(block)?);
        }

        let default_upstreams = match HclReader::single_block(&body, "default")? {
            Some(b) => Upstream::parse_upstreams(b)?,
            None => Vec::new(),
        };

        let cache = CacheConfig::parse(&body)?;

        Ok(SharedConfig {
            forwards,
            default_upstreams,
            cache,
        })
    }

    pub fn to_hcl(&self) -> String {
        let mut body = Body::builder();
        for z in &self.forwards {
            body = body.add_block(z.to_block());
        }
        let mut d = Block::builder("default");
        for u in &self.default_upstreams {
            d = d.add_block(u.upstream_block());
        }
        body = body.add_block(d.build());
        body = body.add_block(self.cache.to_block());
        hcl::to_string(&body.build()).expect("a Body always serializes to HCL")
    }
}
