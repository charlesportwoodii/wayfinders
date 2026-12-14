use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use serde::de::DeserializeOwned;

use super::csrf_token::CsrfToken;
use super::{Authed, CsrfRejection, Password};
use crate::http::ui::Shared;

/// Largest form body read by `CsrfForm`.
const FORM_LIMIT: usize = 1024 * 1024;

/// A form body from a logged-in user that carries the session's `csrf` field.
///
/// A missing or wrong token is 403. `T` must accept (or ignore) the extra `csrf` field, so it
/// must not use `deny_unknown_fields`.
#[derive(Debug)]
pub struct CsrfForm<T>(pub T);

impl<T: DeserializeOwned> FromRequest<Shared> for CsrfForm<T> {
    type Rejection = CsrfRejection;

    async fn from_request(req: Request, state: &Shared) -> Result<Self, CsrfRejection> {
        let (mut parts, body) = req.into_parts();
        let authed = Authed::from_request_parts(&mut parts, state)
            .await
            .map_err(CsrfRejection::Login)?;
        let is_form = parts
            .headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("application/x-www-form-urlencoded"));
        if !is_form {
            return Err(CsrfRejection::Status(StatusCode::UNSUPPORTED_MEDIA_TYPE));
        }
        let bytes = axum::body::to_bytes(body, FORM_LIMIT)
            .await
            .map_err(|_| CsrfRejection::Status(StatusCode::PAYLOAD_TOO_LARGE))?;
        let token: CsrfToken =
            serde_urlencoded::from_bytes(&bytes).map_err(|_| CsrfRejection::Forbidden)?;
        if !Password::constant_eq(&token.csrf, &authed.csrf) {
            return Err(CsrfRejection::Forbidden);
        }
        serde_urlencoded::from_bytes(&bytes)
            .map(CsrfForm)
            .map_err(|_| CsrfRejection::Status(StatusCode::BAD_REQUEST))
    }
}
