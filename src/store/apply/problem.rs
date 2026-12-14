use super::ProblemKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub key: String,
    pub kind: ProblemKind,
    pub detail: String,
}
