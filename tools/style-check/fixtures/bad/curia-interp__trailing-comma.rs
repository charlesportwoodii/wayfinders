// style-fixture-path: src/dns/forward.rs
pub struct Forward;

impl Forward {
    pub fn run(&self, e: String) {
        curia::warn!("upstream failed: {e}",);
    }
}
