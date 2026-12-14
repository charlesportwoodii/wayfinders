//! Forwarding page: forward zones, default upstreams and the cache. All of it is the one
//! `shared.hcl` key, so every save is checked by the writer and carries its ModifyIndex.

mod forms;
mod loaded;
mod routes;
mod service;
mod view;
mod zone_label;

use axum::Router;
use axum::routing::get;

use super::Shared;
use loaded::Loaded;
use service::ForwardsPageService;
use zone_label::ZoneLabel;

pub struct ForwardsPage;

impl ForwardsPage {
    pub fn routes() -> Router<Shared> {
        Router::new().route("/forwards", get(routes::show).post(routes::save))
    }
}
