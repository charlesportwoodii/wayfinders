use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use super::{ApiMessage, ResultInfo};
use crate::errors::ApiError;

/// Every API reply: `{success, errors, messages, result, result_info}`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct Envelope<T: Serialize> {
    pub success: bool,
    pub errors: Vec<ApiMessage>,
    pub messages: Vec<ApiMessage>,
    pub result: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_info: Option<ResultInfo>,
    #[serde(skip)]
    status: StatusCode,
    #[serde(skip)]
    etag: Option<u64>,
}

impl<T: Serialize> Envelope<T> {
    pub fn ok(result: T) -> Envelope<T> {
        Envelope {
            success: true,
            errors: Vec::new(),
            messages: Vec::new(),
            result: Some(result),
            result_info: None,
            status: StatusCode::OK,
            etag: None,
        }
    }

    pub fn list(result: T, info: ResultInfo) -> Envelope<T> {
        Envelope {
            result_info: Some(info),
            ..Envelope::ok(result)
        }
    }

    pub fn with_message(mut self, m: ApiMessage) -> Envelope<T> {
        self.messages.push(m);
        self
    }

    pub fn with_status(mut self, status: StatusCode) -> Envelope<T> {
        self.status = status;
        self
    }

    /// Marks a reply built from this node's local copy because Consul is down. `false`
    /// leaves the reply as it is.
    pub fn marked_local(self, local: bool) -> Envelope<T> {
        if local {
            self.with_message(ApiMessage::new(
                1006,
                "consul unreachable, data from local copy",
            ))
        } else {
            self
        }
    }

    /// A reply holding what `pick` takes from this reply's result, with the same `ETag`.
    pub fn map_result<U: Serialize>(
        self,
        pick: impl FnOnce(T) -> Option<U>,
    ) -> Result<Envelope<U>, ApiError> {
        let etag = self.etag;
        let result = self
            .result
            .and_then(pick)
            .ok_or_else(|| ApiError::Internal("the change returned nothing".into()))?;
        Ok(Envelope::ok(result).with_etag(etag))
    }

    /// The index sent as the `ETag` header, if any.
    pub fn etag(&self) -> Option<u64> {
        self.etag
    }

    /// Sends `index` as the `ETag` header. `None` sends none.
    pub fn with_etag(mut self, index: Option<u64>) -> Envelope<T> {
        self.etag = index;
        self
    }
}

impl Envelope<()> {
    /// A failed reply.
    pub fn failed(status: StatusCode, errors: Vec<ApiMessage>) -> Envelope<()> {
        Envelope {
            success: false,
            errors,
            messages: Vec::new(),
            result: None,
            result_info: None,
            status,
            etag: None,
        }
    }
}

impl<T: Serialize> IntoResponse for Envelope<T> {
    fn into_response(self) -> Response {
        let status = self.status;
        let etag = self.etag;
        let mut resp = (status, Json(self)).into_response();
        if let Some(i) = etag
            && let Ok(v) = format!("\"{i}\"").parse()
        {
            resp.headers_mut().insert(axum::http::header::ETAG, v);
        }
        resp
    }
}
