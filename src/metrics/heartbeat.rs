use std::collections::HashMap;

use serde::Deserialize;

use super::NodeMetrics;

/// The parts of another node's `nodes/<name>` value that metrics and the token page read.
/// A heartbeat from an older node may lack `metrics` and `token_last_used`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Heartbeat {
    /// Unix milliseconds of the write.
    #[serde(default)]
    pub at: u64,
    #[serde(default)]
    pub metrics: Option<NodeMetrics>,
    #[serde(default)]
    pub token_last_used: HashMap<String, u64>,
}
