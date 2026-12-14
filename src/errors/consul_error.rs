#[derive(Debug, thiserror::Error)]
pub enum ConsulError {
    #[error("consul request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("consul returned status {0}")]
    Status(u16),
    #[error("consul response not understood: {0}")]
    Bad(String),
    #[error("consul denied the request (bad or missing token): {0}")]
    Denied(String),
    #[error("bad consul url")]
    Url,
}
