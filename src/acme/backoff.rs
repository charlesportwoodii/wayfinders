use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::AcmeTiming;

/// The shared failure record in `acme/backoff`. No node issues before `next_at_ms`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backoff {
    pub failures: u32,
    pub next_at_ms: u64,
    pub last_error: String,
    pub node: String,
}

impl Backoff {
    /// The record after one more failure: the wait starts at `backoff_start` and doubles up to
    /// `backoff_max`.
    pub fn after_failure(
        prev: Option<&Backoff>,
        now: SystemTime,
        timing: &AcmeTiming,
        error: String,
        node: String,
    ) -> Backoff {
        let failures = prev.map_or(0, |b| b.failures).saturating_add(1);
        let factor = 2u32.saturating_pow(failures - 1);
        let wait = timing
            .backoff_start
            .saturating_mul(factor)
            .min(timing.backoff_max);
        Backoff {
            failures,
            next_at_ms: Self::ms(now).saturating_add(wait.as_millis() as u64),
            last_error: error,
            node,
        }
    }

    pub fn allows(&self, now: SystemTime) -> bool {
        Self::ms(now) >= self.next_at_ms
    }

    fn ms(t: SystemTime) -> u64 {
        t.duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}
