use std::sync::atomic::AtomicBool;

use tokio::sync::Mutex;

use super::idle::Idle;
use crate::config::Upstream;

pub(crate) struct Member {
    pub(in crate::dns) upstream: Upstream,
    pub(in crate::dns) healthy: AtomicBool,
    /// The one reusable stream of a TCP or TLS upstream. A query takes it out while it uses
    /// it, so the lock is never held across I/O and concurrent queries open their own.
    pub(super) idle: Mutex<Option<Idle>>,
}

impl Member {
    pub(super) fn new(upstream: Upstream) -> Member {
        Member {
            upstream,
            healthy: AtomicBool::new(true),
            idle: Mutex::new(None),
        }
    }
}
