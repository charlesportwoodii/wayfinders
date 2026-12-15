/// A TXT record this node made in Cloudflare, so it can delete it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxtRecord {
    pub zone_id: String,
    pub record_id: String,
    pub name: String,
}

impl TxtRecord {
    pub fn new(zone_id: String, record_id: String, name: String) -> TxtRecord {
        TxtRecord {
            zone_id,
            record_id,
            name,
        }
    }
}
