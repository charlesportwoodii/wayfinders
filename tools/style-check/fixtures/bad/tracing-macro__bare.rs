// style-fixture-path: src/dns/pool.rs
use tracing::info;

pub struct Pool;

impl Pool {
    pub fn run(&self) {
        info!("pool started");
    }
}
