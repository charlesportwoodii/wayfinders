use serde::{Deserialize, Serialize};

use super::{DnsRecord, SrvData};

/// A record in a request body. POST and PUT send every field they need; PATCH sends only the
/// fields to change, plus `id` inside a batch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RecordInput {
    pub id: Option<String>,
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub content: Option<String>,
    pub ttl: Option<u32>,
    pub comment: Option<String>,
    pub priority: Option<u16>,
    pub data: Option<SrvData>,
}

impl RecordInput {
    /// The whole record this patch makes of `base`: every field the patch leaves out keeps
    /// the value it has in `base`.
    /// A patch that changes the type keeps no priority or data it did not send.
    pub fn patched(&self, base: &DnsRecord) -> RecordInput {
        let same_kind = self
            .kind
            .as_deref()
            .is_none_or(|k| k.eq_ignore_ascii_case(&base.kind));
        RecordInput {
            id: None,
            name: self.name.clone().or_else(|| Some(base.name.clone())),
            kind: self.kind.clone().or_else(|| Some(base.kind.clone())),
            content: self.content.clone().or_else(|| Some(base.content.clone())),
            ttl: self.ttl.or(Some(base.ttl)),
            comment: self.comment.clone().or_else(|| base.comment.clone()),
            priority: self.priority.or(base.priority.filter(|_| same_kind)),
            data: self
                .data
                .clone()
                .or_else(|| base.data.clone().filter(|_| same_kind)),
        }
    }
}
