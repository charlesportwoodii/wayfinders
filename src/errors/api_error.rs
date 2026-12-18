use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use super::{ConsulError, WriteError};
use crate::http::api::{ApiMessage, Envelope};
use crate::store::SaveOutcome;
use crate::validate::Severity;

/// Every way an API request fails. The status, the code and the envelope come from here only.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    BadJson(String),
    #[error("the request is not valid")]
    Invalid(Vec<ApiMessage>),
    #[error("{0}")]
    NotFound(String),
    #[error("this route does not take that method")]
    WrongMethod,
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    NeedsConfirm(String),
    #[error("the stored value changed since the index in If-Match")]
    Precondition,
    #[error("consul can't be reached; DNS keeps working, editing is paused")]
    Unavailable,
    #[error("a valid bearer token is required")]
    Unauthenticated,
    #[error("too many requests with a bad token from this address; wait a minute")]
    TooManyFailures,
    #[error("the token's scopes do not allow this")]
    Forbidden,
    #[error("{0}")]
    Internal(String),
}

impl ApiError {
    pub const BAD_JSON: u32 = 1000;
    pub const VALIDATION: u32 = 1001;
    pub const NOT_FOUND: u32 = 1002;
    pub const CONFLICT: u32 = 1003;
    pub const NEEDS_CONFIRM: u32 = 1004;
    pub const PRECONDITION: u32 = 1005;
    pub const UNAVAILABLE: u32 = 1006;
    pub const UNAUTHENTICATED: u32 = 1007;
    pub const FORBIDDEN: u32 = 1008;
    pub const INTERNAL: u32 = 1009;

    /// One validation problem at `pointer`.
    pub fn invalid(pointer: impl Into<String>, message: impl Into<String>) -> ApiError {
        ApiError::Invalid(vec![ApiMessage::at(Self::VALIDATION, pointer, message)])
    }

    pub fn code(&self) -> u32 {
        match self {
            ApiError::BadJson(_) => Self::BAD_JSON,
            ApiError::Invalid(_) => Self::VALIDATION,
            ApiError::NotFound(_) | ApiError::WrongMethod => Self::NOT_FOUND,
            ApiError::Conflict(_) => Self::CONFLICT,
            ApiError::NeedsConfirm(_) => Self::NEEDS_CONFIRM,
            ApiError::Precondition => Self::PRECONDITION,
            ApiError::Unavailable => Self::UNAVAILABLE,
            ApiError::Unauthenticated | ApiError::TooManyFailures => Self::UNAUTHENTICATED,
            ApiError::Forbidden => Self::FORBIDDEN,
            ApiError::Internal(_) => Self::INTERNAL,
        }
    }

    pub fn status(&self) -> StatusCode {
        match self {
            ApiError::BadJson(_) => StatusCode::BAD_REQUEST,
            ApiError::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
            ApiError::NotFound(_) => StatusCode::NOT_FOUND,
            ApiError::WrongMethod => StatusCode::METHOD_NOT_ALLOWED,
            ApiError::Conflict(_) | ApiError::NeedsConfirm(_) => StatusCode::CONFLICT,
            ApiError::Precondition => StatusCode::PRECONDITION_FAILED,
            ApiError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            ApiError::Unauthenticated => StatusCode::UNAUTHORIZED,
            ApiError::TooManyFailures => StatusCode::TOO_MANY_REQUESTS,
            ApiError::Forbidden => StatusCode::FORBIDDEN,
            ApiError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// The error a save outcome stands for, or `None` when it saved.
    pub fn from_outcome(out: SaveOutcome) -> Option<ApiError> {
        match out {
            SaveOutcome::Saved { .. } => None,
            SaveOutcome::Conflict { .. } => Some(ApiError::Conflict(
                "the value changed on another node; nothing was overwritten".into(),
            )),
            SaveOutcome::NeedsBulkConfirm { removed, total } => {
                Some(ApiError::NeedsConfirm(format!(
                    "this change removes {removed} of {total} records; send it again with confirm_bulk"
                )))
            }
            SaveOutcome::Invalid(issues) => Some(ApiError::Invalid({
                let list: Vec<ApiMessage> = issues
                    .into_iter()
                    .filter(|i| i.severity == Severity::Error)
                    .map(|i| match i.name {
                        Some(n) => ApiMessage::new(Self::VALIDATION, format!("{n}: {}", i.message)),
                        None => ApiMessage::new(Self::VALIDATION, i.message),
                    })
                    .collect();
                if list.is_empty() {
                    vec![ApiMessage::new(Self::VALIDATION, "the change is not valid")]
                } else {
                    list
                }
            })),
        }
    }
}

impl From<WriteError> for ApiError {
    fn from(e: WriteError) -> ApiError {
        match e {
            WriteError::Consul(ConsulError::Denied(m)) => {
                curia::error!("consul denied an api write", { "detail": m });
                ApiError::Internal("consul rejected this node's access token".into())
            }
            WriteError::Consul(_) => ApiError::Unavailable,
            WriteError::Bad(m) => {
                curia::error!("api write refused", { "detail": m });
                ApiError::Internal("the write failed; see the node log".into())
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status();
        let errors = match self {
            ApiError::Invalid(list) => list,
            other => vec![ApiMessage::new(other.code(), other.to_string())],
        };
        Envelope::failed(status, errors).into_response()
    }
}
