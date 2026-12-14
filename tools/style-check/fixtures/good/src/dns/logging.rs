// style-fixture-path: src/dns/logging.rs
use tracing_subscriber::fmt;

pub struct Logging;

impl Logging {
    pub fn run(&self) {
        curia::info!("started", { "id": "1" });
        curia::warn!("failed", { "error": "x" },);
    }
}
