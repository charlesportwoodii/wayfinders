use super::{Diff, Failure};

/// What a comparison found. It is clean only when both lists are empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub diffs: Vec<Diff>,
    pub failures: Vec<Failure>,
}

impl Report {
    pub fn is_clean(&self) -> bool {
        self.diffs.is_empty() && self.failures.is_empty()
    }

    /// The closing line of an unclean report.
    pub fn summary(&self) -> String {
        format!(
            "{} difference(s), {} unanswered question(s)",
            self.diffs.len(),
            self.failures.len()
        )
    }
}
