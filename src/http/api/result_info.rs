use serde::Serialize;

/// Paging facts of a list reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ResultInfo {
    pub page: u32,
    pub per_page: u32,
    /// Items on this page.
    pub count: usize,
    pub total_count: usize,
    /// The Consul ModifyIndex of the list, for lists stored under one key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modify_index: Option<u64>,
}
