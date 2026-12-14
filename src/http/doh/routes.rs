use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Query as UrlQuery, State};
use axum::http::HeaderMap;
use axum::response::Response;

use super::{DohAnswer, Params};
use crate::dns::Engine;

pub(super) async fn get_query(
    State(engine): State<Arc<Engine>>,
    UrlQuery(p): UrlQuery<Params>,
) -> Response {
    DohAnswer::new(&engine).for_query_param(&p.dns).await
}

pub(super) async fn post_query(
    State(engine): State<Arc<Engine>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    DohAnswer::new(&engine).for_post(&headers, &body).await
}
