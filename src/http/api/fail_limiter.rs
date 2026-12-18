use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Counts bad-token requests per client IP. Its own instance, apart from the UI login
/// limiter, so an agent with a bad token never locks the operator out of the UI.
pub struct FailLimiter {
    tries: usize,
    window: Duration,
    /// The failures per IP, and when stale ones were last dropped.
    inner: Mutex<(HashMap<IpAddr, Vec<Instant>>, Instant)>,
}

impl FailLimiter {
    /// The UI login limit: 5 in 60 seconds.
    pub const TRIES: usize = 5;
    pub const WINDOW: Duration = Duration::from_secs(60);
    /// Most client IPs held at once. A new IP past this is not counted until a sweep frees room.
    pub const MAX_IPS: usize = 4096;

    pub fn new() -> FailLimiter {
        Self::with(Self::TRIES, Self::WINDOW)
    }

    pub fn with(tries: usize, window: Duration) -> FailLimiter {
        FailLimiter {
            tries,
            window,
            inner: Mutex::new((HashMap::new(), Instant::now())),
        }
    }

    /// True when `ip` has used up its bad tries in the window.
    pub fn blocked(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let mut f = self.inner.lock().unwrap();
        match f.0.get_mut(&ip) {
            Some(v) => {
                v.retain(|t| now.saturating_duration_since(*t) < self.window);
                v.len() >= self.tries
            }
            None => false,
        }
    }

    /// Counts one bad-token request from `ip`.
    pub fn fail(&self, ip: IpAddr) {
        let now = Instant::now();
        let window = self.window;
        let mut guard = self.inner.lock().unwrap();
        let (by_ip, swept) = &mut *guard;
        // Stale IPs are dropped at most once per window, so a flood of new IPs does not scan
        // the map on every request.
        if now.saturating_duration_since(*swept) >= window {
            by_ip.retain(|_, v| {
                v.retain(|t| now.saturating_duration_since(*t) < window);
                !v.is_empty()
            });
            *swept = now;
        }
        if by_ip.len() >= Self::MAX_IPS && !by_ip.contains_key(&ip) {
            return;
        }
        by_ip.entry(ip).or_default().push(now);
    }

    /// Client IPs held now.
    pub fn tracked(&self) -> usize {
        self.inner.lock().unwrap().0.len()
    }
}

impl Default for FailLimiter {
    fn default() -> Self {
        Self::new()
    }
}
