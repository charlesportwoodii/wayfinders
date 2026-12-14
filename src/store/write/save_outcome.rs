use crate::validate::Issue;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved { index: u64 },
    Conflict { current_index: u64 },
    NeedsBulkConfirm { removed: usize, total: usize },
    Invalid(Vec<Issue>),
}
