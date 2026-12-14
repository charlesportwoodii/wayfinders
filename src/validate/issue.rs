use hickory_proto::rr::Name;

use super::Severity;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub severity: Severity,
    pub name: Option<Name>,
    pub message: String,
}

impl Issue {
    pub(super) fn error(name: Option<Name>, message: String) -> Self {
        Self {
            severity: Severity::Error,
            name,
            message,
        }
    }

    pub(super) fn warning(name: Option<Name>, message: String) -> Self {
        Self {
            severity: Severity::Warning,
            name,
            message,
        }
    }

    /// The blocking issues of a refused save, as one sentence list.
    pub fn text_of(issues: &[Issue]) -> String {
        issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .map(|i| i.message.as_str())
            .collect::<Vec<_>>()
            .join(". ")
    }
}
