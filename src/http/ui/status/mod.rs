//! Status page: this node, the peer, Consul and the upstreams. Read only.

mod clock_text;
mod node_status;
mod routes;
mod service;
mod view;

use axum::Router;
use axum::routing::get;

use super::Shared;
use clock_text::ClockText;
use node_status::NodeStatus;
use service::StatusPageService;

pub struct StatusPage;

impl StatusPage {
    pub fn routes() -> Router<Shared> {
        Router::new().route("/status", get(routes::show))
    }
}
