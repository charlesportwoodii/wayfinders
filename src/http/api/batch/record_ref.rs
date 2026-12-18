use serde::{Deserialize, Serialize};

/// `{ "id": "..." }`: one entry of a batch's `deletes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordRef {
    pub id: String,
}
