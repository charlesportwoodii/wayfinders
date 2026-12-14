use serde::Deserialize;

/// What a node writes under `nodes/<name>`.
#[derive(Deserialize)]
pub struct NodeStatus {
    pub applied_index: u64,
    pub at: u64,
    #[serde(default)]
    pub version: String,
}
