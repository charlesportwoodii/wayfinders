use hickory_proto::rr::Name;

use crate::errors::ApiError;
use crate::store::Applier;

/// A zone named in a path: its KV label and its absolute lowercase name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneId {
    pub label: String,
    pub name: Name,
}

impl ZoneId {
    /// `Example.Test.` and `example.test` name the same zone.
    pub fn parse(text: &str) -> Result<ZoneId, ApiError> {
        let label = text.trim().trim_end_matches('.').to_ascii_lowercase();
        let bad = || ApiError::NotFound(format!("no zone named {}", text.trim()));
        if label.is_empty() || !Applier::is_valid_zone_name(&label) {
            return Err(bad());
        }
        let mut name = Name::from_ascii(&label).map_err(|_| bad())?;
        name.set_fqdn(true);
        Ok(ZoneId { label, name })
    }

    pub fn key(&self) -> String {
        format!("zones/{}", self.label)
    }
}
