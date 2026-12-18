//! The HTTPS front door: DoH and the web UI on one TCP port.

pub mod api;
mod doh;
pub mod metrics;
mod server;
pub mod ui;

use std::sync::Arc;

use axum::Router;
use axum::routing::get;

use crate::dns::Engine;
use crate::metrics::MetricsRegistry;

pub use doh::DohApi;
pub use server::HttpServer;

/// The DoH router plus a health check.
pub struct HttpApp;

impl HttpApp {
    pub fn router(engine: Arc<Engine>, metrics: Arc<MetricsRegistry>) -> Router {
        DohApi::router(engine, metrics).route("/healthz", get(|| async { "ok" }))
    }
}
