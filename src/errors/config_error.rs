#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read config file: {0}")]
    Io(#[from] std::io::Error),
    #[error("HCL syntax error: {0}")]
    Syntax(String),
    #[error("invalid config: {0}")]
    Invalid(String),
}
