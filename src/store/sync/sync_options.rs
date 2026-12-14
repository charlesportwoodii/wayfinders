use std::time::Duration;

/// Timing knobs. `Default` is the production setting; tests use shorter values.
#[derive(Debug, Clone)]
pub struct SyncOptions {
    /// How often `nodes/<node_name>` is rewritten.
    pub node_status_every: Duration,
    /// Wait time of one blocking query.
    pub max_wait: Duration,
    /// First retry delay after a Consul error. It doubles up to `backoff_max`.
    pub backoff_start: Duration,
    pub backoff_max: Duration,
}

impl Default for SyncOptions {
    fn default() -> Self {
        SyncOptions {
            node_status_every: Duration::from_secs(30),
            max_wait: Duration::from_secs(60),
            backoff_start: Duration::from_secs(1),
            backoff_max: Duration::from_secs(30),
        }
    }
}
