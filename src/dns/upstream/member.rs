use std::sync::atomic::AtomicBool;

use super::conn::ConnPool;
use crate::config::Upstream;

pub(crate) struct Member {
    pub(in crate::dns) upstream: Upstream,
    pub(in crate::dns) healthy: AtomicBool,
    /// Pipelined connections of a TCP or TLS upstream; unused for UDP.
    pub(super) conns: ConnPool,
}

impl Member {
    pub(super) fn new(upstream: Upstream) -> Member {
        Member {
            upstream,
            healthy: AtomicBool::new(true),
            conns: ConnPool::new(),
        }
    }
}
