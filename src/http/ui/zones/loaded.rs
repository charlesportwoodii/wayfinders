use hickory_proto::rr::Name;

use crate::store::Applier;
use crate::zone::Zone;

/// A zone read from KV with the ModifyIndex it came from.
pub struct Loaded {
    pub label: String,
    pub name: Name,
    pub zone: Zone,
    pub index: u64,
}

impl Loaded {
    pub fn zone_name(label: &str) -> Option<(String, Name)> {
        if !Applier::is_valid_zone_name(label) {
            return None;
        }
        let label = label.trim_end_matches('.').to_ascii_lowercase();
        let mut name = Name::from_ascii(&label).ok()?;
        name.set_fqdn(true);
        Some((label, name))
    }
}
