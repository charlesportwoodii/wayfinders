use std::sync::Arc;
use std::time::{Duration, Instant};

use moka::Expiry;

use super::Key;
use super::entry::Entry;

/// Evicts an entry once its TTL and the stale window have both passed. Fresh or stale is
/// decided by the cache on tokio's clock; this only bounds how long memory is held.
pub(super) struct EntryExpiry {
    window: Duration,
}

impl EntryExpiry {
    pub(super) fn new(window: Duration) -> EntryExpiry {
        EntryExpiry { window }
    }

    fn life(&self, entry: &Entry) -> Duration {
        Duration::from_secs(u64::from(entry.ttl)) + self.window
    }
}

impl Expiry<Key, Arc<Entry>> for EntryExpiry {
    fn expire_after_create(&self, _: &Key, value: &Arc<Entry>, _: Instant) -> Option<Duration> {
        Some(self.life(value))
    }

    fn expire_after_update(
        &self,
        _: &Key,
        value: &Arc<Entry>,
        _: Instant,
        _: Option<Duration>,
    ) -> Option<Duration> {
        Some(self.life(value))
    }
}
