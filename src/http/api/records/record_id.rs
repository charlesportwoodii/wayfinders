use ring::digest;

use super::DnsRecord;

/// Record IDs, computed from what a record holds. They are not stored: an ID stays the same
/// while its record is unchanged and changes when the record changes.
pub struct RecordId;

impl RecordId {
    /// 16 lowercase hex characters: the first 8 bytes of SHA-256 over the lowercase name,
    /// the type, the content, the priority and the SRV data.
    pub fn of(r: &DnsRecord) -> String {
        let data = r
            .data
            .as_ref()
            .map(|d| {
                format!(
                    "{} {} {} {}",
                    d.priority,
                    d.weight,
                    d.port,
                    d.target.to_ascii_lowercase()
                )
            })
            .unwrap_or_default();
        let priority = r.priority.map(|p| p.to_string()).unwrap_or_default();
        let input = format!(
            "{}\0{}\0{}\0{}\0{}",
            r.name.to_ascii_lowercase(),
            r.kind.to_ascii_uppercase(),
            r.content,
            priority,
            data
        );
        digest::digest(&digest::SHA256, input.as_bytes()).as_ref()[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}
