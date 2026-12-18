//! Zones list and zone page: add, edit and delete records, edit the SOA, create and delete
//! zones. Every form carries the KV ModifyIndex it was rendered from; the writer refuses a save
//! made from an older one, so nothing is overwritten without notice.

mod forms;
mod loaded;
mod record_kind;
mod routes;
mod service;
mod ttl;
mod view;

use axum::Router;
use axum::routing::{get, post};

use super::Shared;
use loaded::Loaded;
pub(crate) use record_kind::RecordKind;
use service::ZonePageService;
use ttl::Ttl;

pub struct ZonesPage;

impl ZonesPage {
    pub fn routes() -> Router<Shared> {
        Router::new()
            .route("/zones", get(routes::list).post(routes::create))
            .route("/zones/{zone}", get(routes::show))
            .route("/zones/{zone}/delete", post(routes::delete_zone))
            .route("/zones/{zone}/records", post(routes::add_record))
            .route("/zones/{zone}/records/{idx}", post(routes::edit_record))
            .route(
                "/zones/{zone}/records/{idx}/delete",
                post(routes::delete_record),
            )
            .route("/zones/{zone}/soa", post(routes::save_soa))
    }
}
