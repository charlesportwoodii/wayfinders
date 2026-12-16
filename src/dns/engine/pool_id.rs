use hickory_proto::rr::Name;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PoolId {
    /// The name is the forward zone name as written in the config.
    Forward(Name),
    Default,
}

impl PoolId {
    /// `default`, or the forward zone name, for logs.
    pub fn label(&self) -> String {
        match self {
            Self::Forward(name) => name.to_string(),
            Self::Default => "default".to_string(),
        }
    }
}
