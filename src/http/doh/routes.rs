use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Query as UrlQuery, State};
use axum::http::HeaderMap;
use axum::response::Response;

use super::{DohAnswer, Params};
use crate::dns::WireAnswer;

pub(super) async fn get_query(
    State(answer): State<Arc<WireAnswer>>,
    UrlQuery(p): UrlQuery<Params>,
) -> Response {
    DohAnswer::new(&answer).for_query_param(&p.dns).await
}

pub(super) async fn post_query(
    State(answer): State<Arc<WireAnswer>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    DohAnswer::new(&answer).for_post(&headers, &body).await
}
