// style-fixture-path: src/dns/pool.rs
pub struct Pool;

impl Pool {
    pub fn run(&self) {
        tracing::event!(tracing::Level::INFO, "pool started");
    }
}
