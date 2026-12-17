//! DNS resolution: the snapshot, the forwarder trait, and the engine that picks an answer.

mod cache;
mod engine;
mod frame;
mod health;
mod server;
mod snapshot;
mod upstream;

pub use crate::errors::ForwardError;
pub use cache::{Cache, CacheHit};
pub use engine::{Engine, Forwarded, Forwarder, PoolId, Resolution, Step};
pub(crate) use frame::Frame;
pub use server::{DnsServer, UdpBind};
pub(crate) use server::{EndGuard, WireAnswer};
pub use snapshot::{SharedSnapshot, Snapshot};
pub use upstream::{ForwardLog, UpstreamPools};
