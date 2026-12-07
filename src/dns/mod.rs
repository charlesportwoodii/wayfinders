//! DNS resolution: the snapshot, the forwarder trait, and the engine that picks an answer.

pub mod cache;
pub mod engine;
pub mod health;
pub mod server;
pub mod snapshot;
pub mod upstream;

pub use engine::{Engine, ForwardError, Forwarded, Forwarder, PoolId, Resolution, Step};
pub use snapshot::{SharedSnapshot, Snapshot};
pub use upstream::UpstreamPools;
