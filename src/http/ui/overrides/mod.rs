//! Overrides page: a table of fixed name -> address answers. Every form carries the KV
//! ModifyIndex it was rendered from; the writer refuses a save made from an older one.

mod forms;
mod loaded;
mod routes;
mod service;
mod view;

use axum::Router;
use axum::routing::get;

use super::Shared;
use loaded::Loaded;
use service::OverridesPageService;

pub struct OverridesPage;

impl OverridesPage {
    pub fn routes() -> Router<Shared> {
        Router::new().route("/overrides", get(routes::show).post(routes::save))
    }
}
