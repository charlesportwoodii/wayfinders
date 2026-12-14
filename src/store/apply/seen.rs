use std::collections::BTreeMap;

use hickory_proto::rr::Name;

/// What the syncer last saw in KV for one zone key. The bulk-removal rule measures a new
/// value against `base`, the same base the Writer used, not against the served snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    /// Consul ModifyIndex of the value that was judged.
    pub index: u64,
    /// Record count of that value.
    pub count: usize,
    /// Record count the value was judged against.
    pub base: usize,
}

pub type SeenMap = BTreeMap<Name, Seen>;
