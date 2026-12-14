// style-fixture-path: src/errors/mod.rs
pub struct Report {
    pub code: u32,
}

pub enum Severity {
    Low,
    High,
}

pub enum Kind {
    Parse,
    Write,
}
