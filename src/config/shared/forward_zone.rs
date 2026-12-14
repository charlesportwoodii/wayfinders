use hcl::Block;
use hickory_proto::rr::Name;

use super::Upstream;
use crate::errors::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardZone {
    pub name: Name,
    pub upstreams: Vec<Upstream>,
}

impl ForwardZone {
    pub(crate) fn parse(block: &Block) -> Result<Self, ConfigError> {
        let label = match block.labels() {
            [l] => l.as_str(),
            _ => {
                return Err(ConfigError::Invalid(
                    "`forward` needs exactly one label, for example forward \"lexa\"".into(),
                ));
            }
        };
        let name = Name::from_ascii(label)
            .map_err(|e| ConfigError::Invalid(format!("zone name `{label}`: {e}")))?;
        Ok(Self {
            name,
            upstreams: Upstream::parse_upstreams(block.body())?,
        })
    }

    pub(crate) fn to_block(&self) -> Block {
        let mut b = Block::builder("forward").add_label(self.name.to_ascii());
        for u in &self.upstreams {
            b = b.add_block(u.upstream_block());
        }
        b.build()
    }
}
