use crate::dns::Forwarded;

/// A cache lookup result: within its TTL, or past it but inside the stale window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheHit {
    /// TTLs counted down by the time the entry has been stored.
    Fresh(Forwarded),
    /// Every TTL set to `Cache::STALE_TTL`.
    Stale(Forwarded),
}
