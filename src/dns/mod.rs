//! DNS resolution: the snapshot, the forwarder trait, and the engine that picks an answer.

mod cache;
mod engine;
mod health;
mod server;
mod snapshot;
mod upstream;

pub use crate::errors::ForwardError;
pub use engine::{Engine, Forwarded, Forwarder, PoolId, Resolution, Step};
pub use server::DnsServer;
pub(crate) use server::{EndGuard, ResponseMeta};
pub use snapshot::{SharedSnapshot, Snapshot};
pub use upstream::UpstreamPools;
