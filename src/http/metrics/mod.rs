//! `/metrics` (this node) and `/metrics/cluster` (every node). No login: scrapers read them.

mod routes;
mod service;

use std::sync::Arc;

use axum::Router;
use axum::routing::get;

use crate::metrics::ClusterView;
pub use service::MetricsService;

pub struct MetricsApp;

impl MetricsApp {
    pub fn router(cluster: Arc<ClusterView>) -> Router {
        Router::new()
            .route("/metrics", get(routes::local))
            .route("/metrics/cluster", get(routes::cluster))
            .with_state(cluster)
    }
}
