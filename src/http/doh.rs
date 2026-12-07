//! DNS over HTTPS (RFC 8484) at `/dns-query`. No login.

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query as UrlQuery, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hickory_proto::op::{Message, MessageType, OpCode, ResponseCode};
use serde::Deserialize;

use crate::dns::Engine;
use crate::dns::server::response_metadata;

const DNS_MESSAGE: &str = "application/dns-message";
/// The largest DNS message there is (RFC 1035 over TCP).
const MAX_MESSAGE: usize = 65535;

pub fn router(engine: Arc<Engine>) -> Router {
    Router::new()
        .route("/dns-query", get(get_query).post(post_query))
        .layer(DefaultBodyLimit::max(MAX_MESSAGE))
        .with_state(engine)
}

#[derive(Deserialize)]
struct Params {
    dns: String,
}

async fn get_query(State(engine): State<Arc<Engine>>, UrlQuery(p): UrlQuery<Params>) -> Response {
    // Base64 inflates by 4/3, so anything longer than this cannot fit in 65535 bytes.
    if p.dns.len() > MAX_MESSAGE.div_ceil(3) * 4 {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    match URL_SAFE_NO_PAD.decode(p.dns.as_bytes()) {
        Ok(bytes) => answer(&engine, &bytes).await,
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
    }
}

async fn post_query(
    State(engine): State<Arc<Engine>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let is_dns = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|t| t.trim().eq_ignore_ascii_case(DNS_MESSAGE))
        });
    if !is_dns {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    answer(&engine, &body).await
}

async fn answer(engine: &Engine, wire: &[u8]) -> Response {
    if wire.len() > MAX_MESSAGE {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let Ok(request) = Message::from_vec(wire) else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    let mut reply = Message::response(request.metadata.id, OpCode::Query);
    reply.queries = request.queries.clone();
    reply.metadata.recursion_desired = request.metadata.recursion_desired;
    reply.metadata.recursion_available = true;
    let mut max_age = 0;

    if request.metadata.message_type != MessageType::Query {
        reply.metadata.response_code = ResponseCode::FormErr;
    } else if request.metadata.op_code != OpCode::Query {
        reply.metadata.response_code = ResponseCode::NotImp;
    } else if request.queries.len() != 1 {
        reply.metadata.response_code = ResponseCode::FormErr;
    } else {
        let res = engine.resolve(&request.queries[0]).await;
        reply.metadata = response_metadata(&request.metadata, &res);
        max_age = res
            .answers
            .iter()
            .chain(&res.authority)
            .map(|r| r.ttl)
            .min()
            .unwrap_or(0);
        reply.answers = res.answers;
        reply.authorities = res.authority;
    }

    match reply.to_vec() {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, DNS_MESSAGE.to_string()),
                (header::CACHE_CONTROL, format!("max-age={max_age}")),
            ],
            bytes,
        )
            .into_response(),
        Err(error) => {
            tracing::warn!(%error, "cannot encode DoH reply");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
