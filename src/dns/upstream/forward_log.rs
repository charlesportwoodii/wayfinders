use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use hickory_proto::rr::Name;
use tokio::time::Instant;

use crate::config::Upstream;

/// Per message and pool: when the last line was written, and how many were held back since.
type Seen = HashMap<(&'static str, String), (Instant, u64)>;

/// Writes the forward warnings, at most one line per message and pool in each window. The
/// next line let through carries how many were held back.
pub struct ForwardLog {
    every: Duration,
    last: Mutex<Seen>,
}

impl ForwardLog {
    pub const LOG_EVERY: Duration = Duration::from_secs(1);

    const ATTEMPT_FAILED: &'static str = "upstream attempt failed";
    const FORWARD_FAILED: &'static str = "forward failed";
    const FORWARD_SLOW: &'static str = "forward slow";
    const SERVED_STALE: &'static str = "served stale";

    pub fn new(every: Duration) -> ForwardLog {
        ForwardLog {
            every,
            last: Mutex::new(HashMap::new()),
        }
    }

    /// `Some(held back since the last line)` when a line may be written now, else `None`.
    pub fn admit(&self, message: &'static str, pool: &str) -> Option<u64> {
        let now = Instant::now();
        let mut last = self.last.lock().unwrap();
        match last.get_mut(&(message, pool.to_string())) {
            Some((at, held)) if now.duration_since(*at) < self.every => {
                *held += 1;
                None
            }
            Some((at, held)) => {
                let out = *held;
                *at = now;
                *held = 0;
                Some(out)
            }
            None => {
                last.insert((message, pool.to_string()), (now, 0));
                Some(0)
            }
        }
    }

    pub fn attempt_failed(&self, pool: &str, up: &Upstream, error: &str, elapsed: Duration) {
        if let Some(suppressed) = self.admit(Self::ATTEMPT_FAILED, pool) {
            curia::warn!("upstream attempt failed", {
                "pool": pool.to_string(),
                "upstream": up.addr.to_string(),
                "protocol": up.protocol.as_str(),
                "error": error.to_string(),
                "elapsed_ms": elapsed.as_millis() as u64,
                "suppressed": suppressed
            });
        }
    }

    pub fn forward_failed(&self, pool: &str, error: &str, elapsed: Duration) {
        if let Some(suppressed) = self.admit(Self::FORWARD_FAILED, pool) {
            curia::warn!("forward failed", {
                "pool": pool.to_string(),
                "error": error.to_string(),
                "elapsed_ms": elapsed.as_millis() as u64,
                "suppressed": suppressed
            });
        }
    }

    pub fn forward_slow(&self, pool: &str, upstream: &Upstream, elapsed: Duration) {
        if let Some(suppressed) = self.admit(Self::FORWARD_SLOW, pool) {
            curia::warn!("forward slow", {
                "pool": pool.to_string(),
                "upstream": upstream.addr.to_string(),
                "elapsed_ms": elapsed.as_millis() as u64,
                "suppressed": suppressed
            });
        }
    }

    pub fn served_stale(&self, pool: &str, name: &Name) {
        if let Some(suppressed) = self.admit(Self::SERVED_STALE, pool) {
            curia::info!("served stale", {
                "pool": pool.to_string(),
                "name": name.to_string(),
                "suppressed": suppressed
            });
        }
    }
}
