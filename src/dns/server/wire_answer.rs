use std::net::SocketAddr;
use std::sync::Arc;

use hickory_proto::op::{Edns, Message, MessageType, OpCode, ResponseCode};
use tokio::time::Instant;

use super::response_meta::ResponseMeta;
use super::wire_reply::WireReply;
use crate::dns::Engine;
use crate::metrics::MetricsRegistry;
use crate::metrics::labels::{DropReason, ListenerLabel, StepLabel};

/// Answers one DNS message in wire format, and counts it. DoH and the DoT/TCP stream
/// listener share it.
pub(crate) struct WireAnswer {
    engine: Arc<Engine>,
    query_log: bool,
    metrics: Arc<MetricsRegistry>,
}

impl WireAnswer {
    /// UDP payload size offered in the OPT record of a reply.
    const EDNS_PAYLOAD: u16 = 1232;

    pub(crate) fn new(
        engine: Arc<Engine>,
        query_log: bool,
        metrics: Arc<MetricsRegistry>,
    ) -> WireAnswer {
        WireAnswer {
            engine,
            query_log,
            metrics,
        }
    }

    pub(crate) fn metrics(&self) -> &Arc<MetricsRegistry> {
        &self.metrics
    }

    /// The reply to `wire`, or `None` when the bytes are not a DNS message.
    pub(crate) async fn answer(
        &self,
        wire: &[u8],
        client: Option<SocketAddr>,
        listener: ListenerLabel,
    ) -> Option<WireReply> {
        let started = Instant::now();
        let Ok(request) = Message::from_vec(wire) else {
            self.metrics.dropped(listener, DropReason::FormErr);
            return None;
        };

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

        let refused = if request.metadata.message_type != MessageType::Query {
            Some(ResponseCode::FormErr)
        } else if request.metadata.op_code != OpCode::Query {
            Some(ResponseCode::NotImp)
        } else if request.queries.len() != 1 {
            Some(ResponseCode::FormErr)
        } else {
            None
        };
        if let Some(code) = refused {
            reply.metadata.response_code = code;
            let reason = if code == ResponseCode::NotImp {
                DropReason::NotImp
            } else {
                DropReason::FormErr
            };
            self.metrics.dropped(listener, reason);
            self.metrics
                .query(listener, StepLabel::Error, code, started.elapsed());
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
            self.metrics.query(
                listener,
                StepLabel::of(&res.step),
                res.rcode,
                started.elapsed(),
            );
            if let Some(z) = &res.zone {
                self.metrics.zone_query(z, res.rcode);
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
                self.metrics.dropped(listener, DropReason::EncodeFailed);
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
