use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::Histogram;
use super::labels::UpstreamResult;

/// Per-upstream counters, latency and health, keyed by pool and upstream address. Rebuilt
/// when the upstream config changes.
pub struct UpstreamTable {
    keys: Vec<(String, String)>,
    /// pool -> upstream -> slot, so a lookup by `&str` allocates nothing.
    index: HashMap<String, HashMap<String, usize>>,
    counts: Vec<AtomicU64>,
    durations: Vec<Histogram>,
    healthy: Vec<AtomicU64>,
}

impl UpstreamTable {
    /// A table for `keys` (pool, upstream), carrying over what `old` had for the same keys.
    pub fn new(keys: &[(String, String)], old: Option<&UpstreamTable>) -> UpstreamTable {
        let mut keys: Vec<(String, String)> = keys.to_vec();
        keys.sort();
        keys.dedup();
        let mut index: HashMap<String, HashMap<String, usize>> = HashMap::new();
        for (i, (p, u)) in keys.iter().enumerate() {
            index.entry(p.clone()).or_default().insert(u.clone(), i);
        }
        let table = UpstreamTable {
            counts: (0..keys.len() * UpstreamResult::COUNT)
                .map(|_| AtomicU64::new(0))
                .collect(),
            durations: keys
                .iter()
                .map(|_| Histogram::new(Histogram::UPSTREAM_BOUNDS))
                .collect(),
            healthy: keys.iter().map(|_| AtomicU64::new(1)).collect(),
            keys,
            index,
        };
        if let Some(old) = old {
            for (i, (p, u)) in table.keys.iter().enumerate() {
                if let Some(j) = old.slot(p, u) {
                    for r in 0..UpstreamResult::COUNT {
                        let v = old.counts[j * UpstreamResult::COUNT + r].load(Ordering::Relaxed);
                        table.counts[i * UpstreamResult::COUNT + r].store(v, Ordering::Relaxed);
                    }
                    table.durations[i].absorb(&old.durations[j]);
                    table.healthy[i]
                        .store(old.healthy[j].load(Ordering::Relaxed), Ordering::Relaxed);
                }
            }
        }
        table
    }

    pub fn slot(&self, pool: &str, upstream: &str) -> Option<usize> {
        self.index.get(pool)?.get(upstream).copied()
    }

    pub fn attempt(&self, pool: &str, upstream: &str, result: UpstreamResult, elapsed: Duration) {
        if let Some(i) = self.slot(pool, upstream) {
            self.counts[i * UpstreamResult::COUNT + result.index()].fetch_add(1, Ordering::Relaxed);
            self.durations[i].observe(elapsed);
        }
    }

    /// Sets the health of `upstream` in every pool that holds it.
    pub fn set_healthy(&self, upstream: &str, up: bool) {
        for (i, (_, u)) in self.keys.iter().enumerate() {
            if u == upstream {
                self.healthy[i].store(u64::from(up), Ordering::Relaxed);
            }
        }
    }

    pub fn keys(&self) -> &[(String, String)] {
        &self.keys
    }

    pub fn count(&self, slot: usize, result: UpstreamResult) -> u64 {
        self.counts[slot * UpstreamResult::COUNT + result.index()].load(Ordering::Relaxed)
    }

    pub fn duration(&self, slot: usize) -> &Histogram {
        &self.durations[slot]
    }

    pub fn healthy(&self, slot: usize) -> bool {
        self.healthy[slot].load(Ordering::Relaxed) == 1
    }
}
