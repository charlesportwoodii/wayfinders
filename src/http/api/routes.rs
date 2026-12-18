use std::sync::Arc;

use axum::extract::{FromRequestParts, MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use axum::Json;
use utoipa::OpenApi;

use super::{ApiDoc, ApiState, Bearer, Envelope, TokenView};
use crate::errors::ApiError;
use crate::metrics::Metric;

/// Counts every `/api/v1` request by its route template and final status.
pub(super) async fn count_request(
    State(st): State<Arc<ApiState>>,
    matched: Option<MatchedPath>,
    req: Request,
    next: Next,
) -> Response {
    let route = matched.map_or_else(|| "unmatched".to_string(), |m| m.as_str().to_string());
    let resp = next.run(req).await;
    st.metrics.add(
        Metric::ApiRequestsTotal,
        &[("route", &route), ("status", resp.status().as_str())],
        1,
    );
    resp
}

/// Every `/api/v1` request passes here first: no live token, no handler.
pub(super) async fn require_token(
    State(st): State<Arc<ApiState>>,
    req: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = req.into_parts();
    match Bearer::from_request_parts(&mut parts, &st).await {
        Ok(b) => {
            parts.extensions.insert(b);
            next.run(Request::from_parts(parts, body)).await
        }
        Err(e) => e.into_response(),
    }
}

#[utoipa::path(get, path = "/api/v1/user/tokens/verify", tag = "tokens", security(("bearer" = [])), responses((status = 200, body = Envelope<TokenView>)))]
pub async fn verify(bearer: Bearer) -> Envelope<TokenView> {
    Envelope::ok(TokenView::of(&bearer.token))
}

pub(super) async fn openapi() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

pub(super) async fn not_found() -> ApiError {
    ApiError::NotFound("no such route".into())
}

pub(super) async fn wrong_method() -> ApiError {
    ApiError::WrongMethod
}
