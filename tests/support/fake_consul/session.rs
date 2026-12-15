use std::time::{Duration, Instant};

/// A session ends when `ttl` passes with no renew.
#[derive(Clone)]
pub struct Session {
    pub ttl: Duration,
    pub last_renew: Instant,
}

impl Session {
    pub fn new(ttl: Duration) -> Session {
        Session {
            ttl,
            last_renew: Instant::now(),
        }
    }

    pub fn expired(&self, now: Instant) -> bool {
        !self.ttl.is_zero() && now.duration_since(self.last_renew) >= self.ttl
    }
}
