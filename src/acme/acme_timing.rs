use std::time::Duration;

/// Every interval the ACME service uses. Tests shorten them; nodes use `default()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcmeTiming {
    /// The first check waits a random time up to this after start.
    pub first_check_max: Duration,
    pub check_every: Duration,
    /// Each later check adds a random time up to this.
    pub check_jitter_max: Duration,
    pub session_ttl: Duration,
    pub session_renew_every: Duration,
    pub lock_delay: Duration,
    pub backoff_start: Duration,
    pub backoff_max: Duration,
    pub propagation_timeout: Duration,
    pub propagation_every: Duration,
}

impl Default for AcmeTiming {
    fn default() -> AcmeTiming {
        AcmeTiming {
            first_check_max: Duration::from_secs(60),
            check_every: Duration::from_secs(12 * 3600),
            check_jitter_max: Duration::from_secs(3600),
            session_ttl: Duration::from_secs(60),
            session_renew_every: Duration::from_secs(20),
            lock_delay: Duration::from_secs(15),
            backoff_start: Duration::from_secs(15 * 60),
            backoff_max: Duration::from_secs(6 * 3600),
            propagation_timeout: Duration::from_secs(5 * 60),
            propagation_every: Duration::from_secs(10),
        }
    }
}
