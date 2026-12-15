use std::time::Duration;

use serde_json::json;

/// A Consul session whose locks are released, not deleted, when it ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRequest {
    pub name: String,
    pub ttl: Duration,
    pub lock_delay: Duration,
}

impl SessionRequest {
    pub fn new(name: String, ttl: Duration, lock_delay: Duration) -> SessionRequest {
        SessionRequest {
            name,
            ttl,
            lock_delay,
        }
    }

    pub(super) fn to_json(&self) -> serde_json::Value {
        json!({
            "Name": self.name,
            "TTL": format!("{}s", self.ttl.as_secs()),
            "LockDelay": format!("{}s", self.lock_delay.as_secs()),
            "Behavior": "release",
        })
    }
}
