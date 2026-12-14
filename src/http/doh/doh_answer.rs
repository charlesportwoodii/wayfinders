use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hickory_proto::op::{Message, MessageType, OpCode, ResponseCode};

use super::{DNS_MESSAGE, DohApi, MAX_MESSAGE};
use crate::dns::Engine;
use crate::dns::ResponseMeta;

/// Turns one DoH request into the HTTP response that carries the DNS answer.
pub(super) struct DohAnswer<'a> {
    engine: &'a Engine,
}

impl<'a> DohAnswer<'a> {
    pub fn new(engine: &'a Engine) -> DohAnswer<'a> {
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
            let res = self.engine.resolve(&request.queries[0]).await;
            reply.metadata = ResponseMeta::for_reply(&request.metadata, &res);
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
                curia::warn!("cannot encode DoH reply", { "error": error.to_string() });
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }
}
