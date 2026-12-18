use serde::Deserialize;

use super::RecordRef;
use crate::http::api::records::RecordInput;

/// Cloudflare's `dns_records/batch` body, plus `confirm_bulk`.
#[derive(Debug, Clone, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct BatchRequest {
    pub deletes: Vec<RecordRef>,
    pub patches: Vec<RecordInput>,
    pub puts: Vec<RecordInput>,
    pub posts: Vec<RecordInput>,
    /// `confirm_empty` is the same flag, under the name the override routes use.
    #[serde(alias = "confirm_empty")]
    pub confirm_bulk: bool,
}

impl BatchRequest {
    pub fn delete(id: &str, confirm_bulk: bool) -> BatchRequest {
        BatchRequest {
            deletes: vec![RecordRef { id: id.to_string() }],
            confirm_bulk,
            ..BatchRequest::default()
        }
    }

    pub fn patch(id: &str, mut input: RecordInput, confirm_bulk: bool) -> BatchRequest {
        input.id = Some(id.to_string());
        BatchRequest {
            patches: vec![input],
            confirm_bulk,
            ..BatchRequest::default()
        }
    }

    pub fn put(id: &str, mut input: RecordInput, confirm_bulk: bool) -> BatchRequest {
        input.id = Some(id.to_string());
        BatchRequest {
            puts: vec![input],
            confirm_bulk,
            ..BatchRequest::default()
        }
    }

    pub fn post(input: RecordInput, confirm_bulk: bool) -> BatchRequest {
        BatchRequest {
            posts: vec![input],
            confirm_bulk,
            ..BatchRequest::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.deletes.is_empty()
            && self.patches.is_empty()
            && self.puts.is_empty()
            && self.posts.is_empty()
    }
}
