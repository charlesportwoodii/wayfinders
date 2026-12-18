use serde::Deserialize;

use super::DnsRecord;

/// `?type=`, `?name=` and `?content=` of a record list.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RecordFilter {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub name: Option<String>,
    pub content: Option<String>,
}

impl RecordFilter {
    /// True when `r` passes every filter given. Type and name match in any case, and a
    /// trailing dot on the name is ignored.
    pub fn keep(&self, r: &DnsRecord) -> bool {
        let type_ok = self
            .kind
            .as_deref()
            .is_none_or(|k| k.eq_ignore_ascii_case(&r.kind));
        let name_ok = self.name.as_deref().is_none_or(|n| {
            let n = n.trim();
            n.strip_suffix('.')
                .unwrap_or(n)
                .eq_ignore_ascii_case(&r.name)
        });
        let content_ok = self.content.as_deref().is_none_or(|c| c == r.content);
        type_ok && name_ok && content_ok
    }
}
