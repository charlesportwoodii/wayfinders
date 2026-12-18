use serde::{Deserialize, Serialize};

use super::FamilySamples;

/// A node's metrics at one moment: what `/metrics` renders and what the heartbeat carries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeMetrics {
    /// Shape version, so a newer node can read an older node's heartbeat.
    pub version: u32,
    pub families: Vec<FamilySamples>,
}

impl NodeMetrics {
    pub const VERSION: u32 = 1;

    /// The value of the series of family `short` with exactly `labels`, if any.
    pub fn value(&self, short: &str, labels: &[(&str, &str)]) -> Option<f64> {
        self.families
            .iter()
            .find(|f| f.name == short)?
            .samples
            .iter()
            .find(|s| {
                s.suffix.is_empty()
                    && s.labels.len() == labels.len()
                    && s.labels
                        .iter()
                        .zip(labels)
                        .all(|((k, v), (lk, lv))| k == lk && v == lv)
            })
            .map(|s| s.value)
    }
}
