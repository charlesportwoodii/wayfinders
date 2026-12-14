#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OverrideError {
    #[error("line {line}: `{value}` is not a valid IP address")]
    BadIp { line: usize, value: String },
    #[error("line {line}: `{value}` is not a valid host name")]
    BadName { line: usize, value: String },
    #[error("line {line}: the IP address has no host name")]
    NoNames { line: usize },
}
