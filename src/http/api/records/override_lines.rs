use std::net::IpAddr;

use hickory_proto::rr::Name;

use super::{DnsRecord, RecordMapper};
use crate::errors::ApiError;
use crate::overrides::{OverrideEntry, Overrides};

/// Rebuilds the hosts-format override list from the API's one-record-per-name view.
pub struct OverrideLines;

impl OverrideLines {
    /// The list `records` describes, keeping the lines of `old` that they leave alone.
    ///
    /// A name keeps its place on an old line while its address and note are unchanged. A name
    /// whose address or note changed, and every new name, gets a line of its own at the end. A
    /// line left with no names is dropped.
    pub fn rebuild(old: &Overrides, records: &[DnsRecord]) -> Result<Overrides, ApiError> {
        let mut wanted: Vec<(String, IpAddr, Option<String>, bool)> =
            Vec::with_capacity(records.len());
        for (i, r) in records.iter().enumerate() {
            let ip: IpAddr = r.content.parse().map_err(|_| {
                ApiError::invalid(
                    format!("/{i}/content"),
                    format!("`{}` is not an IP address", r.content),
                )
            })?;
            wanted.push((r.name.clone(), ip, r.comment.clone(), false));
        }
        let mut entries = Vec::new();
        for line in &old.entries {
            let mut kept = Vec::new();
            for n in &line.names {
                let text = RecordMapper::name_text(n);
                let hit = wanted
                    .iter_mut()
                    .find(|w| !w.3 && w.0 == text && w.1 == line.ip && w.2 == line.note);
                if let Some(w) = hit {
                    w.3 = true;
                    kept.push(n.clone());
                }
            }
            if !kept.is_empty() {
                entries.push(OverrideEntry {
                    ip: line.ip,
                    names: kept,
                    note: line.note.clone(),
                });
            }
        }
        for (i, (name, ip, note, used)) in wanted.into_iter().enumerate() {
            if used {
                continue;
            }
            let n = Name::from_ascii(&name).map_err(|_| {
                ApiError::invalid(format!("/{i}/name"), format!("`{name}` is not a host name"))
            })?;
            entries.push(OverrideEntry {
                ip,
                names: vec![n],
                note,
            });
        }
        Ok(Overrides { entries })
    }
}
