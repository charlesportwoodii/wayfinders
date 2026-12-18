//! Cache of forwarded answers, keyed by (name, type, class). An entry is fresh for its TTL,
//! then stale for `Cache::STALE_WINDOW`, then gone. A name whose refresh failed is marked for
//! `Cache::STALE_REFRESH`, so its stale answer goes out at once.

mod entry;
mod expiry;
mod hit;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use arc_swap::ArcSwap;
use hickory_proto::op::{Query, ResponseCode};
use hickory_proto::rr::{DNSClass, Name, RecordType};
use tokio::time::Instant;

use super::engine::Forwarded;
use entry::Entry;
use expiry::EntryExpiry;
pub use hit::CacheHit;

type Key = (Name, RecordType, DNSClass);
type Store = moka::sync::Cache<Key, Arc<Entry>>;
/// When a refresh of each name last failed, on tokio's clock.
type Marks = moka::sync::Cache<Key, Instant>;

pub struct Cache {
    store: ArcSwap<Store>,
    marks: ArcSwap<Marks>,
    max_ttl: AtomicU32,
    /// Counts resets, so an answer from before a reset is not stored after it.
    generation: AtomicU64,
}

impl Cache {
    /// How long an entry may still answer after its TTL ends (RFC 8767 lower bound).
    pub const STALE_WINDOW: Duration = Duration::from_secs(86_400);
    /// TTL of every record in a stale answer (RFC 8767).
    pub const STALE_TTL: u32 = 30;
    /// After a failed refresh, how long a stale answer goes out without asking the upstreams
    /// again (RFC 8767 failure recheck timer).
    pub const STALE_REFRESH: Duration = Duration::from_secs(30);

    pub fn new(size: usize, max_ttl: u32) -> Cache {
        Cache {
            store: ArcSwap::from_pointee(Self::store(size)),
            marks: ArcSwap::from_pointee(Self::marks(size)),
            max_ttl: AtomicU32::new(max_ttl),
            generation: AtomicU64::new(0),
        }
    }

    /// Drop every entry and take new limits.
    pub fn reset(&self, size: usize, max_ttl: u32) {
        // The generation moves before the store, so a put that saw the old generation
        // either finds it changed or writes into the store being thrown away.
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.max_ttl.store(max_ttl, Ordering::Relaxed);
        self.store.store(Arc::new(Self::store(size)));
        self.marks.store(Arc::new(Self::marks(size)));
    }

    /// Cap every TTL in `f` at the configured maximum.
    pub fn cap(&self, f: &mut Forwarded) {
        let max = self.max_ttl.load(Ordering::Relaxed);
        for r in f.answers.iter_mut().chain(f.authority.iter_mut()) {
            r.ttl = r.ttl.min(max);
        }
    }

    /// A fresh entry with TTLs counted down, a stale one with `STALE_TTL`, or nothing.
    pub fn get(&self, q: &Query) -> Option<CacheHit> {
        let k = Self::key(q);
        let store = self.store.load();
        let entry = store.get(&k)?;
        let elapsed = entry.stored.elapsed();
        let ttl = Duration::from_secs(u64::from(entry.ttl));
        if elapsed < ttl {
            let gone = u32::try_from(elapsed.as_secs()).unwrap_or(u32::MAX);
            return Some(CacheHit::Fresh(Self::with_ttl(&entry.value, |t| {
                t.saturating_sub(gone)
            })));
        }
        if elapsed < ttl + Self::STALE_WINDOW {
            return Some(CacheHit::Stale(Self::with_ttl(&entry.value, |_| {
                Self::STALE_TTL
            })));
        }
        store.invalidate(&k);
        None
    }

    /// Note that refreshing `q` from the upstreams just failed.
    pub fn mark_failed(&self, q: &Query) {
        self.marks.load().insert(Self::key(q), Instant::now());
    }

    /// True while a failed refresh of `q` is younger than `STALE_REFRESH`.
    pub fn refresh_held(&self, q: &Query) -> bool {
        self.marks
            .load()
            .get(&Self::key(q))
            .is_some_and(|at| at.elapsed() < Self::STALE_REFRESH)
    }

    /// Entries held now.
    pub fn entries(&self) -> u64 {
        self.store.load().entry_count()
    }

    /// The current generation; take it before asking an upstream, for `put_if_current`.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Store `f` (TTLs already capped). Failures and records with no TTL are not stored.
    pub fn put(&self, q: &Query, f: &Forwarded) {
        self.put_if_current(self.generation(), q, f);
    }

    /// Like `put`, but only when no reset happened since `generation` was taken.
    pub fn put_if_current(&self, generation: u64, q: &Query, f: &Forwarded) {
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
        let store = self.store.load();
        if self.generation() != generation {
            return;
        }
        store.insert(Self::key(q), Arc::new(entry));
    }

    fn with_ttl(value: &Forwarded, ttl: impl Fn(u32) -> u32) -> Forwarded {
        let mut out = value.clone();
        for r in out.answers.iter_mut().chain(out.authority.iter_mut()) {
            r.ttl = ttl(r.ttl);
        }
        out
    }

    fn store(size: usize) -> Store {
        moka::sync::Cache::builder()
            .max_capacity(size.max(1) as u64)
            .expire_after(EntryExpiry::new(Self::STALE_WINDOW))
            .build()
    }

    /// Marks outlive the window by a little in real time; `refresh_held` decides on tokio's clock.
    fn marks(size: usize) -> Marks {
        moka::sync::Cache::builder()
            .max_capacity(size.max(1) as u64)
            .time_to_live(Self::STALE_REFRESH + Duration::from_secs(1))
            .build()
    }

    fn key(q: &Query) -> Key {
        let mut name = q.name().to_lowercase();
        name.set_fqdn(true);
        (name, q.query_type(), q.query_class())
    }
}
