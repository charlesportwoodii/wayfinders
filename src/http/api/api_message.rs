use serde::Serialize;

use super::ApiSource;

/// One entry of an envelope's `errors` or `messages` list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ApiMessage {
    pub code: u32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ApiSource>,
}

impl ApiMessage {
    pub fn new(code: u32, message: impl Into<String>) -> ApiMessage {
        ApiMessage {
            code,
            message: message.into(),
            source: None,
        }
    }

    /// A validation problem at `pointer` in the request body.
    pub fn at(code: u32, pointer: impl Into<String>, message: impl Into<String>) -> ApiMessage {
        ApiMessage {
            code,
            message: message.into(),
            source: Some(ApiSource {
                pointer: pointer.into(),
            }),
        }
    }
}
