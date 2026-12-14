use hickory_proto::rr::Name;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Override,
    Zone,
    Forward(Name),
    Default,
}
