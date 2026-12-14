use hickory_proto::rr::{Name, RData};

/// A record of a type the UI can edit (A, AAAA, CNAME, TXT, MX, SRV, NS).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneRecord {
    /// Absolute and lowercase.
    pub name: Name,
    /// `None` means the zone default TTL (`SoaFields::ttl`).
    pub ttl: Option<u32>,
    pub data: RData,
    pub note: Option<String>,
}
