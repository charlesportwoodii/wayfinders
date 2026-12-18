//! `/zones` and `/zones/{zone_id}/dns_records`.

mod create_zone_body;
pub(crate) mod routes;
mod service;
mod soa_body;
mod soa_patch;
mod zone_body;
mod zone_id;
mod zone_patch;
mod zones_query;

use std::sync::Arc;

use axum::Router;
use axum::routing::{get, post};

use super::ApiState;
pub use create_zone_body::CreateZoneBody;
pub use service::ZoneApiService;
pub use soa_body::SoaBody;
pub use soa_patch::SoaPatch;
pub use zone_body::ZoneBody;
pub use zone_id::ZoneId;
pub use zone_patch::ZonePatch;
pub use zones_query::ZonesQuery;

pub struct ZonesApi;

impl ZonesApi {
    pub fn routes() -> Router<Arc<ApiState>> {
        Router::new()
            .route("/zones", get(routes::list).post(routes::create))
            .route("/zones/{zone}", get(routes::get).patch(routes::patch))
            .route(
                "/zones/{zone}/dns_records",
                get(routes::records).post(routes::post_record),
            )
            .route("/zones/{zone}/dns_records/batch", post(routes::batch))
            .route(
                "/zones/{zone}/dns_records/{id}",
                get(routes::get_record)
                    .patch(routes::patch_record)
                    .put(routes::put_record)
                    .delete(routes::delete_record),
            )
    }
}
