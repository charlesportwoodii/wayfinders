// style-fixture-path: src/config/node.rs
use serde::Deserialize;

#[derive(Deserialize)]
pub struct NodeConfig {
    #[serde(default = "default_ttl")]
    pub ttl: u32,
}

fn default_ttl() -> u32 {
    3600
}

impl NodeConfig {
    pub fn new(ttl: u32) -> Self {
        // Overrides use a fixed TTL
        Self { ttl }
    }

    pub fn homepage() -> &'static str {
        "https://example.test/docs // not a comment"
    }

    pub fn describe(&self, addr: &str, e: &str) {
        curia::warn!("upstream failed", { "upstream": addr.to_string(), "error": e.to_string() });
        curia::info!("node ready");
    }
}
