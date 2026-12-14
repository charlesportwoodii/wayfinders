use crate::overrides::Overrides;

pub struct Loaded {
    pub overrides: Overrides,
    pub index: u64,
    /// Set when the stored text can't be read; the table then starts empty.
    pub unreadable: Option<String>,
}
