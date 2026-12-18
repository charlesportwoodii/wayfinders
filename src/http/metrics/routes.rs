use std::sync::Arc;

use axum::extract::State;
use axum::response::Response;

use super::MetricsService;
use crate::metrics::ClusterView;

pub(super) async fn local(State(cluster): State<Arc<ClusterView>>) -> Response {
    MetricsService::new(cluster).local()
}

pub(super) async fn cluster(State(cluster): State<Arc<ClusterView>>) -> Response {
    MetricsService::new(cluster).cluster().await
}
