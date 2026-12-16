use hcl::{Block, Body};

use crate::config::HclReader;
use crate::errors::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheConfig {
    pub max_ttl: u32,
    pub size: usize,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            max_ttl: 120,
            size: 32_768,
        }
    }
}

impl CacheConfig {
    pub(crate) fn parse(body: &Body) -> Result<Self, ConfigError> {
        let defaults = Self::default();
        match HclReader::single_block(body, "cache")? {
            Some(b) => Ok(Self {
                max_ttl: match HclReader::opt_u64(b, "max_ttl")? {
                    Some(v) => u32::try_from(v)
                        .map_err(|_| ConfigError::Invalid("`max_ttl` is too large".into()))?,
                    None => defaults.max_ttl,
                },
                size: match HclReader::opt_u64(b, "size")? {
                    Some(v) => usize::try_from(v)
                        .map_err(|_| ConfigError::Invalid("`size` is too large".into()))?,
                    None => defaults.size,
                },
            }),
            None => Ok(defaults),
        }
    }

    pub(crate) fn to_block(&self) -> Block {
        Block::builder("cache")
            .add_attribute(("max_ttl", u64::from(self.max_ttl)))
            .add_attribute(("size", self.size as u64))
            .build()
    }
}
