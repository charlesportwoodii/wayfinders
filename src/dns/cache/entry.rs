use tokio::time::Instant;

use crate::dns::Forwarded;

pub(super) struct Entry {
    pub(super) value: Forwarded,
    pub(super) stored: Instant,
    /// Seconds the entry is fresh: the smallest record TTL, already capped.
    pub(super) ttl: u32,
}
