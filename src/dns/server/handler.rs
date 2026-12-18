use std::sync::Arc;

use hickory_proto::op::{
    Edns, Header, HeaderCounts, MessageType, Metadata, OpCode, Query, ResponseCode,
};
use hickory_proto::rr::Record;
use hickory_server::net::runtime::Time;
use hickory_server::server::{Request, RequestHandler, ResponseHandler, ResponseInfo};
use hickory_server::zone_handler::MessageResponseBuilder;
use tokio::time::Instant;

use super::response_meta::ResponseMeta;
use crate::dns::Engine;
use crate::metrics::MetricsRegistry;
use crate::metrics::labels::{DropReason, ListenerLabel, StepLabel};

/// Maps hickory requests onto `Engine::resolve`, and counts each one.
pub(super) struct Handler {
    engine: Arc<Engine>,
    query_log: bool,
    metrics: Arc<MetricsRegistry>,
    listener: ListenerLabel,
}

impl Handler {
    pub(super) fn new(
        engine: Arc<Engine>,
        query_log: bool,
        metrics: Arc<MetricsRegistry>,
        listener: ListenerLabel,
    ) -> Handler {
        Handler {
            engine,
            query_log,
            metrics,
            listener,
        }
    }

    /// Counts a query refused before resolution, as a drop and as an `error` step.
    fn refused(&self, code: ResponseCode, started: Instant) {
        let reason = if code == ResponseCode::NotImp {
            DropReason::NotImp
        } else {
            DropReason::FormErr
        };
        self.metrics.dropped(self.listener, reason);
        self.metrics
            .query(self.listener, StepLabel::Error, code, started.elapsed());
    }
}

#[async_trait::async_trait]
impl RequestHandler for Handler {
    async fn handle_request<R: ResponseHandler, T: Time>(
        &self,
        request: &Request,
        mut reply: R,
    ) -> ResponseInfo {
        let started = Instant::now();
        // Echo the client's EDNS size (never below 512); UDP truncation is measured against it.
        let edns = request.edns.as_ref().map(|req| {
            let mut e = Edns::new();
            e.set_max_payload(req.max_payload().max(512));
            e.set_version(0);
            e
        });
        let builder = MessageResponseBuilder::new(&request.queries, edns.as_ref());

        let sent = if request.metadata.message_type != MessageType::Query
            || request.metadata.op_code != OpCode::Query
        {
            let code = if request.metadata.message_type == MessageType::Query {
                ResponseCode::NotImp
            } else {
                ResponseCode::FormErr
            };
            self.refused(code, started);
            reply
                .send_response(builder.error_msg(&request.metadata, code))
                .await
        } else if let Ok(info) = request.request_info() {
            let query: &Query = info.query.original();
            let res = self.engine.resolve(query).await;
            if self.query_log {
                curia::info!("query", {
                    "name": query.name().to_string(),
                    "type": query.query_type().to_string(),
                    "client": request.src().to_string(),
                    "result": res.rcode.to_string(),
                    "step": format!("{:?}", res.step)
                });
            }
            self.metrics.query(
                self.listener,
                StepLabel::of(&res.step),
                res.rcode,
                started.elapsed(),
            );
            if let Some(z) = &res.zone {
                self.metrics.zone_query(z, res.rcode);
            }
            let meta = ResponseMeta::for_reply(&request.metadata, &res);
            let none = std::iter::empty::<&Record>();
            let response = builder.build(meta, &res.answers, &res.authority, none.clone(), none);
            reply.send_response(response).await
        } else {
            self.refused(ResponseCode::FormErr, started);
            reply
                .send_response(builder.error_msg(&request.metadata, ResponseCode::FormErr))
                .await
        };

        match sent {
            Ok(info) => {
                if info.truncation {
                    self.metrics.truncated(self.listener);
                }
                info
            }
            Err(error) => {
                self.metrics.dropped(self.listener, DropReason::SendFailed);
                curia::warn!("failed to send DNS reply", {
                    "error": error.to_string(),
                    "client": request.src().to_string()
                });
                let metadata =
                    Metadata::new(request.metadata.id, MessageType::Response, OpCode::Query);
                ResponseInfo::from(Header {
                    metadata,
                    counts: HeaderCounts::default(),
                })
            }
        }
    }
}
