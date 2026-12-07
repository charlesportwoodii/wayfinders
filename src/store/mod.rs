//! Sync of the Consul KV tree into the live snapshot and the local copy on disk.

pub mod apply;
pub mod local;
pub mod sync;
pub mod write;

pub use apply::{ApplyOutcome, Problem, ProblemKind, apply};
pub use local::LocalCopy;
pub use sync::{SyncHandle, SyncOptions, SyncStatus, Syncer};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("local copy io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("local copy is damaged: {0}")]
    Bad(String),
}
