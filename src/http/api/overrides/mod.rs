//! `/overrides/dns_records`: overrides as one record per name and address.

pub(crate) mod routes;
mod service;

use std::sync::Arc;

use axum::Router;
use axum::routing::{get, post};

use super::ApiState;
pub use service::OverrideApiService;

pub struct OverridesApi;

impl OverridesApi {
    pub fn routes() -> Router<Arc<ApiState>> {
        Router::new()
            .route(
                "/overrides/dns_records",
                get(routes::list).post(routes::post),
            )
            .route("/overrides/dns_records/batch", post(routes::batch))
            .route(
                "/overrides/dns_records/{id}",
                get(routes::get)
                    .patch(routes::patch)
                    .put(routes::put)
                    .delete(routes::delete),
            )
    }
}
