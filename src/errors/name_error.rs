#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    #[error("The name is empty.")]
    Empty,
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    OutsideZone(String),
}
