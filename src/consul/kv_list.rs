use super::KvEntry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KvList {
    pub index: u64,
    pub entries: Vec<KvEntry>,
}
