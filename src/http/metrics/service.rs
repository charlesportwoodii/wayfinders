use std::sync::Arc;

use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};

use crate::metrics::{ClusterView, PrometheusText};

/// `/metrics` and `/metrics/cluster` in the Prometheus text format.
pub struct MetricsService {
    cluster: Arc<ClusterView>,
}

impl MetricsService {
    pub fn new(cluster: Arc<ClusterView>) -> MetricsService {
        MetricsService { cluster }
    }

    pub fn local(&self) -> Response {
        Self::text(self.cluster.render_local())
    }

    pub async fn cluster(&self) -> Response {
        Self::text(self.cluster.render_cluster().await)
    }

    fn text(body: String) -> Response {
        ([(CONTENT_TYPE, PrometheusText::CONTENT_TYPE)], body).into_response()
    }
}
