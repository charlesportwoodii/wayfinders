use std::sync::atomic::AtomicBool;

use super::conn::ConnPool;
use crate::config::Upstream;

pub(crate) struct Member {
    pub(in crate::dns) upstream: Upstream,
    pub(in crate::dns) healthy: AtomicBool,
    /// `ip:port`, made once: the metric label of this upstream.
    pub(in crate::dns) addr_text: String,
    /// Pipelined connections of a TCP or TLS upstream; unused for UDP.
    pub(super) conns: ConnPool,
}

impl Member {
    pub(super) fn new(upstream: Upstream) -> Member {
        Member {
            addr_text: upstream.addr.to_string(),
            upstream,
            healthy: AtomicBool::new(true),
            conns: ConnPool::new(),
        }
    }
}
