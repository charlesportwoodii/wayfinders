//! The HTTPS front door: DoH and the web UI on one TCP port.

mod doh;
mod server;
pub mod ui;

use std::sync::Arc;

use axum::Router;
use axum::routing::get;

use crate::dns::Engine;

pub use doh::DohApi;
pub use server::HttpServer;

/// The DoH router plus a health check.
pub struct HttpApp;

impl HttpApp {
    pub fn router(engine: Arc<Engine>) -> Router {
        DohApi::router(engine).route("/healthz", get(|| async { "ok" }))
    }
}
