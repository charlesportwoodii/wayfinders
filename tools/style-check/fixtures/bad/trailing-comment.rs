// style-fixture-path: src/ttl.rs
pub struct Ttl;

impl Ttl {
    pub fn fixed() -> u32 {
        let ttl = 3600; // overrides use a fixed TTL
        ttl
    }
}
