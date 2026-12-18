//! The syncer: watches the KV prefix and keeps the snapshot and local copy current.
//!
//! DNS data never depends on Consul being up: the local copy is loaded and swapped in before
//! the first request, and every Consul error only marks `consul_ok = false` and backs off.

mod run;
mod sync_handle;
mod sync_options;
mod sync_status;
mod syncer;

pub use sync_handle::SyncHandle;
pub use sync_options::SyncOptions;
pub use sync_status::SyncStatus;
pub use syncer::{OnChange, OnHeartbeat, OnTls, Syncer};
