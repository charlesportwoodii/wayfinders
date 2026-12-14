use crate::errors::ConfigError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenerKind {
    Udp,
    Tcp,
    Dot,
    Doq,
    DohH3,
    Https,
}

impl ListenerKind {
    pub(crate) fn from_label(s: &str) -> Result<Self, ConfigError> {
        Ok(match s {
            "udp" => Self::Udp,
            "tcp" => Self::Tcp,
            "dot" => Self::Dot,
            "doq" => Self::Doq,
            "doh3" => Self::DohH3,
            "https" => Self::Https,
            other => {
                return Err(ConfigError::Invalid(format!(
                    "unknown listener kind `{other}` (use udp, tcp, dot, doq, doh3, https)"
                )));
            }
        })
    }
}
