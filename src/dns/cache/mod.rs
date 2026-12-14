//! LRU cache of forwarded answers, keyed by (name, type, class).

mod entry;
mod inner;

use std::num::NonZeroUsize;
use std::sync::Mutex;

use hickory_proto::op::{Query, ResponseCode};
use lru::LruCache;
use tokio::time::Instant;

use super::engine::Forwarded;
use entry::Entry;
use inner::{Inner, Key};

pub struct Cache {
    inner: Mutex<Inner>,
}

impl Cache {
    pub fn new(size: usize, max_ttl: u32) -> Cache {
        Cache {
            inner: Mutex::new(Inner {
                lru: LruCache::new(Self::capacity(size)),
                max_ttl,
            }),
        }
    }

    /// Drop every entry and take new limits.
    pub fn reset(&self, size: usize, max_ttl: u32) {
        let mut inner = self.inner.lock().unwrap();
        inner.lru = LruCache::new(Self::capacity(size));
        inner.max_ttl = max_ttl;
    }

    /// Cap every TTL in `f` at the configured maximum.
    pub fn cap(&self, f: &mut Forwarded) {
        let max = self.inner.lock().unwrap().max_ttl;
        for r in f.answers.iter_mut().chain(f.authority.iter_mut()) {
            r.ttl = r.ttl.min(max);
        }
    }

    /// A live entry, with TTLs counted down by the time it has been stored.
    pub fn get(&self, q: &Query) -> Option<Forwarded> {
        let k = Self::key(q);
        let mut inner = self.inner.lock().unwrap();
        let entry = inner.lru.get(&k)?;
        let elapsed = u32::try_from(entry.stored.elapsed().as_secs()).unwrap_or(u32::MAX);
        if elapsed >= entry.ttl {
            inner.lru.pop(&k);
            return None;
        }
        let mut out = entry.value.clone();
        for r in out.answers.iter_mut().chain(out.authority.iter_mut()) {
            r.ttl = r.ttl.saturating_sub(elapsed);
        }
        Some(out)
    }

    /// Store `f` (TTLs already capped). Failures and records with no TTL are not stored.
    pub fn put(&self, q: &Query, f: &Forwarded) {
        if !matches!(f.rcode, ResponseCode::NoError | ResponseCode::NXDomain) {
            return;
        }
        let Some(ttl) = f.answers.iter().chain(&f.authority).map(|r| r.ttl).min() else {
            return;
        };
        if ttl == 0 {
            return;
        }
        let entry = Entry {
            value: f.clone(),
            stored: Instant::now(),
            ttl,
        };
        self.inner.lock().unwrap().lru.put(Self::key(q), entry);
    }

    fn key(q: &Query) -> Key {
        let mut name = q.name().to_lowercase();
        name.set_fqdn(true);
        (name, q.query_type(), q.query_class())
    }

    fn capacity(size: usize) -> NonZeroUsize {
        NonZeroUsize::new(size.max(1)).expect("at least one")
    }
}
