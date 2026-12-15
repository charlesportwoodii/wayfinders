//! HCL configuration: per-node file and shared settings.

mod hcl_reader;
mod node;
mod shared;

pub(crate) use hcl_reader::HclReader;
pub use node::{
    AcmeConfig, AuthConfig, CloudflareConfig, ConsulConfig, ListenerConfig, ListenerKind,
    LogConfig, NodeConfig,
};
pub use shared::{CacheConfig, ForwardZone, Protocol, SharedConfig, Upstream};
