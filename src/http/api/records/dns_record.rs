use serde::Serialize;

use super::SrvData;

/// A DNS record as the API shows it: Cloudflare's record object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct DnsRecord {
    pub id: String,
    /// Full name, lowercase, without the trailing dot.
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub content: String,
    /// `1` means the zone default.
    pub ttl: u32,
    pub comment: Option<String>,
    pub priority: Option<u16>,
    pub data: Option<SrvData>,
    /// True for record types the API and the UI show but do not change.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
}
