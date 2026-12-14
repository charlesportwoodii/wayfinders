use hickory_proto::rr::Name;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PoolId {
    /// The name is the forward zone name as written in the config.
    Forward(Name),
    Default,
}
