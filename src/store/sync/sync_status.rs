use std::collections::BTreeMap;
use std::time::SystemTime;

use crate::store::Problem;

#[derive(Debug, Clone, Default)]
pub struct SyncStatus {
    pub consul_ok: bool,
    pub last_sync: Option<SystemTime>,
    pub index: u64,
    pub problems: Vec<Problem>,
    /// Changes held back since start, by reason (`parse`, `tombstone`, `bulk`, `wipe`).
    pub held: BTreeMap<&'static str, u64>,
}
