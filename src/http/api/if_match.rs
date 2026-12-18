use axum::extract::FromRequestParts;
use axum::http::header::IF_MATCH;
use axum::http::request::Parts;

use crate::errors::ApiError;

/// The ModifyIndex in an `If-Match` header, when there is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IfMatch(pub Option<u64>);

impl IfMatch {
    /// `"123"`, `W/"123"` or `123` give 123.
    pub fn parse(value: &str) -> Option<u64> {
        let v = value.trim();
        let v = v.strip_prefix("W/").unwrap_or(v);
        v.trim_matches('"').parse().ok()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for IfMatch {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<IfMatch, ApiError> {
        match parts.headers.get(IF_MATCH) {
            None => Ok(IfMatch(None)),
            Some(v) => v
                .to_str()
                .ok()
                .and_then(Self::parse)
                .map(|i| IfMatch(Some(i)))
                .ok_or_else(|| ApiError::BadJson("If-Match must hold a modify index".into())),
        }
    }
}
