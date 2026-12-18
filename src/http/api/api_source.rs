use serde::Serialize;

/// Where in the request body a problem is: a JSON Pointer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ApiSource {
    pub pointer: String,
}
