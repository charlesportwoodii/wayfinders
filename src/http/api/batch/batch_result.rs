use serde::Serialize;

use crate::http::api::records::DnsRecord;

/// What a batch did: the records each list touched, with their IDs after the change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct BatchResult {
    pub deletes: Vec<DnsRecord>,
    pub patches: Vec<DnsRecord>,
    pub puts: Vec<DnsRecord>,
    pub posts: Vec<DnsRecord>,
}
