use std::net::SocketAddr;
use std::sync::Arc;

use hickory_proto::op::{Edns, Message, MessageType, OpCode, ResponseCode};

use super::response_meta::ResponseMeta;
use super::wire_reply::WireReply;
use crate::dns::Engine;

/// Answers one DNS message in wire format. DoH and the DoT/TCP stream listener share it.
pub(crate) struct WireAnswer {
    engine: Arc<Engine>,
    query_log: bool,
}

impl WireAnswer {
    /// UDP payload size offered in the OPT record of a reply.
    const EDNS_PAYLOAD: u16 = 1232;

    pub(crate) fn new(engine: Arc<Engine>, query_log: bool) -> WireAnswer {
        WireAnswer { engine, query_log }
    }

    /// The reply to `wire`, or `None` when the bytes are not a DNS message.
    pub(crate) async fn answer(
        &self,
        wire: &[u8],
        client: Option<SocketAddr>,
    ) -> Option<WireReply> {
        let request = Message::from_vec(wire).ok()?;

        let mut reply = Message::response(request.metadata.id, OpCode::Query);
        reply.queries = request.queries.clone();
        reply.metadata.recursion_desired = request.metadata.recursion_desired;
        reply.metadata.recursion_available = true;
        if request.edns.is_some() {
            let mut edns = Edns::new();
            edns.set_max_payload(Self::EDNS_PAYLOAD);
            edns.set_version(0);
            reply.set_edns(edns);
        }
        let mut max_age = 0;

        if request.metadata.message_type != MessageType::Query {
            reply.metadata.response_code = ResponseCode::FormErr;
        } else if request.metadata.op_code != OpCode::Query {
            reply.metadata.response_code = ResponseCode::NotImp;
        } else if request.queries.len() != 1 {
            reply.metadata.response_code = ResponseCode::FormErr;
        } else {
            let query = &request.queries[0];
            let res = self.engine.resolve(query).await;
            if self.query_log {
                curia::info!("query", {
                    "name": query.name().to_string(),
                    "type": query.query_type().to_string(),
                    "client": client.map(|c| c.to_string()).unwrap_or_default(),
                    "result": res.rcode.to_string(),
                    "step": format!("{:?}", res.step)
                });
            }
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
            Ok(bytes) => Some(WireReply { bytes, max_age }),
            Err(error) => {
                curia::warn!("cannot encode DNS reply", { "error": error.to_string() });
                let mut fail = Message::response(request.metadata.id, OpCode::Query);
                fail.queries = request.queries;
                fail.metadata.response_code = ResponseCode::ServFail;
                fail.to_vec()
                    .ok()
                    .map(|bytes| WireReply { bytes, max_age: 0 })
            }
        }
    }
}
