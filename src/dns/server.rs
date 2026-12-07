//! DNS listeners: UDP, TCP, DoT, DoQ and DoH3 over the hickory server, all feeding one `Engine`.
//! `Https` listeners (DoH over TCP plus the UI) belong to the web server and are skipped here.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use hickory_proto::op::{
    Edns, Header, HeaderCounts, MessageType, Metadata, OpCode, Query, ResponseCode,
};
use hickory_proto::rr::Record;
use hickory_server::Server;
use hickory_server::net::runtime::Time;
use hickory_server::server::{Request, RequestHandler, ResponseHandler, ResponseInfo};
use hickory_server::zone_handler::MessageResponseBuilder;
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::engine::{Engine, Resolution};
use crate::config::node::{ListenerConfig, ListenerKind};
use crate::tls::CertStore;

/// Idle time before a TCP or TLS client is dropped, and time allowed for a handshake.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(5);
/// Replies queued per TCP connection.
const TCP_REPLY_BUFFER: usize = 32;
/// ALPN ids from RFC 7858 (DoT), RFC 9250 (DoQ) and RFC 9114 (HTTP/3).
const ALPN_DOT: &[u8] = b"dot";
const ALPN_DOQ: &[u8] = b"doq";
const ALPN_H3: &[u8] = b"h3";

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("cannot listen on {addr} ({kind:?}): {source}")]
    Bind {
        kind: ListenerKind,
        addr: SocketAddr,
        source: io::Error,
    },
    #[error("cannot start {kind:?} listener on {addr}: {message}")]
    Register {
        kind: ListenerKind,
        addr: SocketAddr,
        message: String,
    },
}

/// One running listener: its shutdown switch and the task that waits for it to end.
struct Listener {
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

pub struct DnsServer {
    listeners: Vec<Listener>,
    addrs: Vec<(ListenerKind, SocketAddr)>,
    fatal_tx: UnboundedSender<String>,
    fatal_rx: Option<UnboundedReceiver<String>>,
}

/// Sends a message when its task ends for any reason (end, panic or abort) unless the
/// shutdown token was cancelled first. The receiver turns it into a non-zero exit.
pub(crate) struct EndGuard {
    pub(crate) tx: UnboundedSender<String>,
    pub(crate) cancel: Option<CancellationToken>,
    pub(crate) what: String,
}

impl Drop for EndGuard {
    fn drop(&mut self) {
        if self.cancel.as_ref().is_none_or(|c| !c.is_cancelled()) {
            let _ = self.tx.send(self.what.clone());
        }
    }
}

impl DnsServer {
    /// The bound address of every listener, in the order given to `spawn`.
    pub fn local_addrs(&self) -> Vec<(ListenerKind, SocketAddr)> {
        self.addrs.clone()
    }

    /// The channel that reports a listener that ended without a shutdown request. Take it once.
    pub fn take_fatal(&mut self) -> Option<UnboundedReceiver<String>> {
        self.fatal_rx.take()
    }

    /// A sender for the same channel, for other tasks that must not end (the HTTPS server).
    pub(crate) fn fatal_sender(&self) -> UnboundedSender<String> {
        self.fatal_tx.clone()
    }

    /// Stop one listener task as if its transport died. For tests of the restart rule.
    #[doc(hidden)]
    pub fn kill_listener(&self, index: usize) {
        if let Some(l) = self.listeners.get(index) {
            l.task.abort();
        }
    }

    /// Stop accepting, finish in-flight work and wait for the listener tasks.
    pub async fn shutdown(mut self) {
        let listeners = std::mem::take(&mut self.listeners);
        for l in &listeners {
            l.cancel.cancel();
        }
        for l in listeners {
            let _ = l.task.await;
        }
    }
}

/// Dropping the server stops its listeners at once.
impl Drop for DnsServer {
    fn drop(&mut self) {
        for l in &self.listeners {
            l.task.abort();
        }
    }
}

/// Wait for one listener to end. Ending without a shutdown request means the transport is dead.
async fn supervise(
    mut server: Server<Handler>,
    kind: ListenerKind,
    addr: SocketAddr,
    cancel: CancellationToken,
    tx: UnboundedSender<String>,
) {
    let _guard = EndGuard {
        tx,
        cancel: Some(cancel.clone()),
        what: format!("DNS listener {kind:?} on {addr} stopped"),
    };
    let result = server.block_until_done().await;
    if cancel.is_cancelled() {
        if let Err(error) = result {
            tracing::warn!(%error, ?kind, %addr, "DNS listener ended with an error");
        }
    } else {
        tracing::error!(?result, ?kind, %addr, "DNS listener stopped unexpectedly");
    }
}

/// Start every DNS listener in `listeners` with the query log off.
pub async fn spawn(
    engine: Arc<Engine>,
    listeners: &[ListenerConfig],
    certs: Arc<CertStore>,
) -> Result<DnsServer, ServerError> {
    spawn_with_query_log(engine, listeners, certs, false).await
}

/// Like `spawn`; with `query_log` set, each query logs one `info` line through `tracing`.
pub async fn spawn_with_query_log(
    engine: Arc<Engine>,
    listeners: &[ListenerConfig],
    certs: Arc<CertStore>,
    query_log: bool,
) -> Result<DnsServer, ServerError> {
    // One hickory server per listener, so each transport can be watched on its own.
    let (fatal_tx, fatal_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut out = DnsServer {
        listeners: Vec::new(),
        addrs: Vec::new(),
        fatal_tx: fatal_tx.clone(),
        fatal_rx: Some(fatal_rx),
    };
    for l in listeners {
        let mut server = Server::new(Handler {
            engine: engine.clone(),
            query_log,
        });
        let bind = |source| ServerError::Bind {
            kind: l.kind,
            addr: l.addr,
            source,
        };
        let register = |e: &dyn ToString| ServerError::Register {
            kind: l.kind,
            addr: l.addr,
            message: e.to_string(),
        };
        let bound = match l.kind {
            ListenerKind::Udp => {
                let sock = UdpSocket::bind(l.addr).await.map_err(bind)?;
                let local = sock.local_addr().map_err(bind)?;
                server.register_socket(sock);
                local
            }
            ListenerKind::Tcp => {
                let tcp = TcpListener::bind(l.addr).await.map_err(bind)?;
                let local = tcp.local_addr().map_err(bind)?;
                server.register_listener(tcp, CLIENT_TIMEOUT, TCP_REPLY_BUFFER);
                local
            }
            ListenerKind::Dot => {
                let tcp = TcpListener::bind(l.addr).await.map_err(bind)?;
                let local = tcp.local_addr().map_err(bind)?;
                server
                    .register_tls_listener_with_tls_config(
                        tcp,
                        CLIENT_TIMEOUT,
                        certs.server_config(&[ALPN_DOT]),
                    )
                    .map_err(|e| register(&e))?;
                local
            }
            ListenerKind::Doq => {
                let sock = UdpSocket::bind(l.addr).await.map_err(bind)?;
                let local = sock.local_addr().map_err(bind)?;
                server
                    .register_quic_listener_and_tls_config(
                        sock,
                        CLIENT_TIMEOUT,
                        certs.server_config(&[ALPN_DOQ]),
                    )
                    .map_err(|e| register(&e))?;
                local
            }
            ListenerKind::DohH3 => {
                let sock = UdpSocket::bind(l.addr).await.map_err(bind)?;
                let local = sock.local_addr().map_err(bind)?;
                server
                    .register_h3_listener_with_tls_config(
                        sock,
                        CLIENT_TIMEOUT,
                        certs.server_config(&[ALPN_H3]),
                        None,
                    )
                    .map_err(|e| register(&e))?;
                local
            }
            ListenerKind::Https => continue,
        };
        let cancel = server.shutdown_token().clone();
        let task = tokio::spawn(supervise(
            server,
            l.kind,
            bound,
            cancel.clone(),
            fatal_tx.clone(),
        ));
        out.listeners.push(Listener { cancel, task });
        out.addrs.push((l.kind, bound));
    }
    Ok(out)
}

/// Header of the reply to `request` carrying `res`. Shared with the DoH front door.
pub(crate) fn response_metadata(request: &Metadata, res: &Resolution) -> Metadata {
    let mut meta = Metadata::response_from_request(request);
    meta.response_code = res.rcode;
    meta.authoritative = res.authoritative;
    meta.recursion_available = true;
    meta
}

/// Maps hickory requests onto `Engine::resolve`.
struct Handler {
    engine: Arc<Engine>,
    query_log: bool,
}

#[async_trait::async_trait]
impl RequestHandler for Handler {
    async fn handle_request<R: ResponseHandler, T: Time>(
        &self,
        request: &Request,
        mut reply: R,
    ) -> ResponseInfo {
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
            reply
                .send_response(builder.error_msg(&request.metadata, code))
                .await
        } else if let Ok(info) = request.request_info() {
            let query: &Query = info.query.original();
            let res = self.engine.resolve(query).await;
            if self.query_log {
                tracing::info!(
                    name = %query.name(),
                    qtype = %query.query_type(),
                    client = %request.src(),
                    rcode = %res.rcode,
                    step = ?res.step,
                    "query"
                );
            }
            let meta = response_metadata(&request.metadata, &res);
            let none = std::iter::empty::<&Record>();
            let response = builder.build(meta, &res.answers, &res.authority, none.clone(), none);
            reply.send_response(response).await
        } else {
            reply
                .send_response(builder.error_msg(&request.metadata, ResponseCode::FormErr))
                .await
        };

        sent.unwrap_or_else(|error| {
            tracing::warn!(%error, client = %request.src(), "failed to send DNS reply");
            let metadata = Metadata::new(request.metadata.id, MessageType::Response, OpCode::Query);
            ResponseInfo::from(Header {
                metadata,
                counts: HeaderCounts::default(),
            })
        })
    }
}
