use std::sync::Arc;

use axum::extract::{Path, State};

use super::{CreateZoneBody, ZoneApiService, ZoneBody, ZonePatch, ZonesQuery};
use crate::errors::ApiError;
use crate::http::api::batch::{BatchRequest, BatchResult, RecordRef};
use crate::http::api::records::{DnsRecord, RecordInput, RecordsQuery};
use crate::http::api::{ApiJson, ApiQuery, ApiState, Bearer, ConfirmQuery, Envelope, IfMatch};

type Reply<T> = Result<Envelope<T>, ApiError>;

#[utoipa::path(get, path = "/api/v1/zones", tag = "zones", description = "Query: page, per_page, name", security(("bearer" = [])), responses((status = 200, body = Envelope<Vec<ZoneBody>>)))]
pub async fn list(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    ApiQuery(q): ApiQuery<ZonesQuery>,
) -> Reply<Vec<ZoneBody>> {
    ZoneApiService::new(st).list(&b, q.paging(), q.name).await
}

#[utoipa::path(post, path = "/api/v1/zones", tag = "zones", request_body = CreateZoneBody, security(("bearer" = [])), responses((status = 200, body = Envelope<ZoneBody>)))]
pub async fn create(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    ApiJson(body): ApiJson<CreateZoneBody>,
) -> Reply<ZoneBody> {
    ZoneApiService::new(st).create(&b, body).await
}

#[utoipa::path(get, path = "/api/v1/zones/{zone_id}", tag = "zones", params(("zone_id" = String, Path)), security(("bearer" = [])), responses((status = 200, body = Envelope<ZoneBody>)))]
pub async fn get(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path(zone): Path<String>,
) -> Reply<ZoneBody> {
    ZoneApiService::new(st).get(&b, &zone).await
}

#[utoipa::path(patch, path = "/api/v1/zones/{zone_id}", tag = "zones", params(("zone_id" = String, Path)), request_body = ZonePatch, security(("bearer" = [])), responses((status = 200, body = Envelope<ZoneBody>)))]
pub async fn patch(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path(zone): Path<String>,
    IfMatch(m): IfMatch,
    ApiJson(body): ApiJson<ZonePatch>,
) -> Reply<ZoneBody> {
    ZoneApiService::new(st).patch(&b, &zone, m, body).await
}

#[utoipa::path(get, path = "/api/v1/zones/{zone_id}/dns_records", tag = "zones", description = "Query: page, per_page, type, name, content", params(("zone_id" = String, Path)), security(("bearer" = [])), responses((status = 200, body = Envelope<Vec<DnsRecord>>)))]
pub async fn records(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path(zone): Path<String>,
    ApiQuery(q): ApiQuery<RecordsQuery>,
) -> Reply<Vec<DnsRecord>> {
    ZoneApiService::new(st).records(&b, &zone, q).await
}

#[utoipa::path(post, path = "/api/v1/zones/{zone_id}/dns_records", tag = "zones", description = "Query: confirm_bulk", params(("zone_id" = String, Path)), request_body = RecordInput, security(("bearer" = [])), responses((status = 200, body = Envelope<DnsRecord>)))]
pub async fn post_record(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path(zone): Path<String>,
    IfMatch(m): IfMatch,
    ApiQuery(c): ApiQuery<ConfirmQuery>,
    ApiJson(input): ApiJson<RecordInput>,
) -> Reply<DnsRecord> {
    ZoneApiService::new(st)
        .post(&b, &zone, m, input, c.confirm_bulk)
        .await
}

#[utoipa::path(post, path = "/api/v1/zones/{zone_id}/dns_records/batch", tag = "zones", params(("zone_id" = String, Path)), request_body = BatchRequest, security(("bearer" = [])), responses((status = 200, body = Envelope<BatchResult>)))]
pub async fn batch(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path(zone): Path<String>,
    IfMatch(m): IfMatch,
    ApiJson(req): ApiJson<BatchRequest>,
) -> Reply<BatchResult> {
    ZoneApiService::new(st).batch(&b, &zone, m, req).await
}

#[utoipa::path(get, path = "/api/v1/zones/{zone_id}/dns_records/{id}", tag = "zones", params(("zone_id" = String, Path), ("id" = String, Path)), security(("bearer" = [])), responses((status = 200, body = Envelope<DnsRecord>)))]
pub async fn get_record(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path((zone, id)): Path<(String, String)>,
) -> Reply<DnsRecord> {
    ZoneApiService::new(st).record(&b, &zone, &id).await
}

#[utoipa::path(patch, path = "/api/v1/zones/{zone_id}/dns_records/{id}", tag = "zones", params(("zone_id" = String, Path), ("id" = String, Path)), request_body = RecordInput, security(("bearer" = [])), responses((status = 200, body = Envelope<DnsRecord>)))]
pub async fn patch_record(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path((zone, id)): Path<(String, String)>,
    IfMatch(m): IfMatch,
    ApiQuery(c): ApiQuery<ConfirmQuery>,
    ApiJson(input): ApiJson<RecordInput>,
) -> Reply<DnsRecord> {
    ZoneApiService::new(st)
        .patch_record(&b, &zone, &id, m, input, c.confirm_bulk)
        .await
}

#[utoipa::path(put, path = "/api/v1/zones/{zone_id}/dns_records/{id}", tag = "zones", params(("zone_id" = String, Path), ("id" = String, Path)), request_body = RecordInput, security(("bearer" = [])), responses((status = 200, body = Envelope<DnsRecord>)))]
pub async fn put_record(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path((zone, id)): Path<(String, String)>,
    IfMatch(m): IfMatch,
    ApiQuery(c): ApiQuery<ConfirmQuery>,
    ApiJson(input): ApiJson<RecordInput>,
) -> Reply<DnsRecord> {
    ZoneApiService::new(st)
        .put_record(&b, &zone, &id, m, input, c.confirm_bulk)
        .await
}

#[utoipa::path(delete, path = "/api/v1/zones/{zone_id}/dns_records/{id}", tag = "zones", description = "Query: confirm_bulk", params(("zone_id" = String, Path), ("id" = String, Path)), security(("bearer" = [])), responses((status = 200, body = Envelope<RecordRef>)))]
pub async fn delete_record(
    State(st): State<Arc<ApiState>>,
    b: Bearer,
    Path((zone, id)): Path<(String, String)>,
    IfMatch(m): IfMatch,
    ApiQuery(c): ApiQuery<ConfirmQuery>,
) -> Reply<RecordRef> {
    ZoneApiService::new(st)
        .delete_record(&b, &zone, &id, m, c.confirm_bulk)
        .await
}
