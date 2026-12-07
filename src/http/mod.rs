//! The HTTPS front door: DoH and (later) the web UI on one TCP port.

pub mod doh;
pub mod server;
pub mod ui;

use std::sync::Arc;

use axum::Router;
use axum::routing::get;

use crate::dns::Engine;

/// The whole app for now: DoH plus a health check. The UI router is merged in here later.
pub fn app(engine: Arc<Engine>) -> Router {
    doh::router(engine).route("/healthz", get(|| async { "ok" }))
}
