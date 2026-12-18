//! DNS over HTTPS (RFC 8484) at `/dns-query`. No login.

mod doh_answer;
mod params;
mod routes;

use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderMap, header};
use axum::routing::get;

use crate::dns::{Engine, WireAnswer};
use crate::metrics::MetricsRegistry;
use doh_answer::DohAnswer;
use params::Params;

const DNS_MESSAGE: &str = "application/dns-message";
/// The largest DNS message there is (RFC 1035 over TCP).
const MAX_MESSAGE: usize = 65535;

pub struct DohApi;

impl DohApi {
    pub fn router(engine: Arc<Engine>, metrics: Arc<MetricsRegistry>) -> Router {
        let answer = Arc::new(WireAnswer::new(engine, false, metrics));
        Router::new()
            .route(
                "/dns-query",
                get(routes::get_query).post(routes::post_query),
            )
            .layer(DefaultBodyLimit::max(MAX_MESSAGE))
            .with_state(answer)
    }

    /// True when the request says its body is a DNS message.
    fn is_dns_message(headers: &HeaderMap) -> bool {
        headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                v.split(';')
                    .next()
                    .is_some_and(|t| t.trim().eq_ignore_ascii_case(DNS_MESSAGE))
            })
    }
}
