use std::time::Duration;

use super::record::Record;

#[derive(Default)]
pub struct State {
    /// (id, name)
    pub zones: Vec<(String, String)>,
    pub records: Vec<Record>,
    pub tokens: Vec<Option<String>>,
    pub next_id: u64,
    /// A new record shows in DoH answers only after this long; `None` means never.
    pub visible_after: Option<Duration>,
    /// When set, every API call fails with this status and message.
    pub fail: Option<(u16, String)>,
}
