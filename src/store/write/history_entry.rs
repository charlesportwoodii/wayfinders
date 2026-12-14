use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub at: SystemTime,
    pub value: Vec<u8>,
}
