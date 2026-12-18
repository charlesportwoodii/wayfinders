/// The outcome of an answer cache lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheResult {
    Fresh,
    Stale,
    Miss,
}

impl CacheResult {
    /// The label name this value goes under.
    pub const LABEL: &'static str = "result";
    pub const COUNT: usize = 3;
    pub const ALL: [CacheResult; 3] = [CacheResult::Fresh, CacheResult::Stale, CacheResult::Miss];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CacheResult::Fresh => "fresh",
            CacheResult::Stale => "stale",
            CacheResult::Miss => "miss",
        }
    }
}
