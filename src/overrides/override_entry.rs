use std::net::IpAddr;

use hickory_proto::rr::Name;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverrideEntry {
    pub ip: IpAddr,
    pub names: Vec<Name>,
    pub note: Option<String>,
}
