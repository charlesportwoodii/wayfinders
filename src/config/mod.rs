//! HCL configuration: per-node file and shared settings.

mod hcl_reader;
mod node;
mod shared;

pub(crate) use hcl_reader::HclReader;
pub use node::{
    AuthConfig, ConsulConfig, ListenerConfig, ListenerKind, LogConfig, NodeConfig, TlsPaths,
};
pub use shared::{CacheConfig, ForwardZone, Protocol, SharedConfig, Upstream};
