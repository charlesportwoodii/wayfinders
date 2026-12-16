use std::sync::Arc;

use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::{DNS_MESSAGE, DohApi, MAX_MESSAGE};
use crate::dns::{Engine, WireAnswer};

/// Turns one DoH request into the HTTP response that carries the DNS answer.
pub(super) struct DohAnswer<'a> {
    engine: &'a Arc<Engine>,
}

impl<'a> DohAnswer<'a> {
    pub fn new(engine: &'a Arc<Engine>) -> DohAnswer<'a> {
        DohAnswer { engine }
    }

    /// The answer to a GET request: `dns` is the base64url query parameter.
    pub async fn for_query_param(&self, dns: &str) -> Response {
        // Base64 inflates by 4/3, so anything longer than this cannot fit in 65535 bytes.
        if dns.len() > MAX_MESSAGE.div_ceil(3) * 4 {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
        match URL_SAFE_NO_PAD.decode(dns.as_bytes()) {
            Ok(bytes) => self.for_wire(&bytes).await,
            Err(_) => StatusCode::BAD_REQUEST.into_response(),
        }
    }

    /// The answer to a POST request: the body is a DNS message when the content type says so.
    pub async fn for_post(&self, headers: &HeaderMap, body: &[u8]) -> Response {
        if !DohApi::is_dns_message(headers) {
            return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
        }
        self.for_wire(body).await
    }

    /// The answer to a DNS message in wire format.
    pub async fn for_wire(&self, wire: &[u8]) -> Response {
        if wire.len() > MAX_MESSAGE {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
        match WireAnswer::new(self.engine.clone(), false)
            .answer(wire, None)
            .await
        {
            Some(reply) => (
                [
                    (header::CONTENT_TYPE, DNS_MESSAGE.to_string()),
                    (header::CACHE_CONTROL, format!("max-age={}", reply.max_age)),
                ],
                reply.bytes,
            )
                .into_response(),
            None => StatusCode::BAD_REQUEST.into_response(),
        }
    }
}
