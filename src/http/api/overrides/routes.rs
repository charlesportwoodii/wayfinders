use std::sync::Arc;

use axum::extract::{Path, State};

use super::OverrideApiService;
use crate::errors::ApiError;
use crate::http::api::batch::{BatchRequest, BatchResult, RecordRef};
use crate::http::api::records::{DnsRecord, RecordInput, RecordsQuery};
use crate::http::api::{ApiJson, ApiQuery, ApiState, Bearer, ConfirmQuery, Envelope, IfMatch};

type Reply<T> = Result<Envelope<T>, ApiError>;

#[utoipa::path(get, path = "/api/v1/overrides/dns_records", tag = "overrides", description = "Query: page, per_page, name, content", security(("bearer" = [])), responses((status = 200, body = Envelope<Vec<DnsRecord>>)))]
pub async fn list(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    ApiQuery(q): ApiQuery<RecordsQuery>,
) -> Reply<Vec<DnsRecord>> {
    OverrideApiService::new(st).list(&b, q).await
}

#[utoipa::path(post, path = "/api/v1/overrides/dns_records", tag = "overrides", request_body = RecordInput, security(("bearer" = [])), responses((status = 200, body = Envelope<DnsRecord>)))]
pub async fn post(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    IfMatch(m): IfMatch,
    ApiQuery(c): ApiQuery<ConfirmQuery>,
    ApiJson(input): ApiJson<RecordInput>,
) -> Reply<DnsRecord> {
    OverrideApiService::new(st)
        .post(&b, m, input, c.confirm_empty)
        .await
}

#[utoipa::path(post, path = "/api/v1/overrides/dns_records/batch", tag = "overrides", request_body = BatchRequest, security(("bearer" = [])), responses((status = 200, body = Envelope<BatchResult>)))]
pub async fn batch(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    IfMatch(m): IfMatch,
    ApiJson(req): ApiJson<BatchRequest>,
) -> Reply<BatchResult> {
    OverrideApiService::new(st).batch(&b, m, req).await
}

#[utoipa::path(get, path = "/api/v1/overrides/dns_records/{id}", tag = "overrides", params(("id" = String, Path)), security(("bearer" = [])), responses((status = 200, body = Envelope<DnsRecord>)))]
pub async fn get(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path(id): Path<String>,
) -> Reply<DnsRecord> {
    OverrideApiService::new(st).record(&b, &id).await
}

#[utoipa::path(patch, path = "/api/v1/overrides/dns_records/{id}", tag = "overrides", params(("id" = String, Path)), request_body = RecordInput, security(("bearer" = [])), responses((status = 200, body = Envelope<DnsRecord>)))]
pub async fn patch(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path(id): Path<String>,
    IfMatch(m): IfMatch,
    ApiQuery(c): ApiQuery<ConfirmQuery>,
    ApiJson(input): ApiJson<RecordInput>,
) -> Reply<DnsRecord> {
    OverrideApiService::new(st)
        .patch(&b, &id, m, input, c.confirm_empty)
        .await
}

#[utoipa::path(put, path = "/api/v1/overrides/dns_records/{id}", tag = "overrides", params(("id" = String, Path)), request_body = RecordInput, security(("bearer" = [])), responses((status = 200, body = Envelope<DnsRecord>)))]
pub async fn put(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path(id): Path<String>,
    IfMatch(m): IfMatch,
    ApiQuery(c): ApiQuery<ConfirmQuery>,
    ApiJson(input): ApiJson<RecordInput>,
) -> Reply<DnsRecord> {
    OverrideApiService::new(st)
        .put(&b, &id, m, input, c.confirm_empty)
        .await
}

#[utoipa::path(delete, path = "/api/v1/overrides/dns_records/{id}", tag = "overrides", description = "Query: confirm_empty", params(("id" = String, Path)), security(("bearer" = [])), responses((status = 200, body = Envelope<RecordRef>)))]
pub async fn delete(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path(id): Path<String>,
    IfMatch(m): IfMatch,
    ApiQuery(c): ApiQuery<ConfirmQuery>,
) -> Reply<RecordRef> {
    OverrideApiService::new(st)
        .delete(&b, &id, m, c.confirm_empty)
        .await
}
