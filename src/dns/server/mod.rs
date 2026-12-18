//! DNS listeners, all feeding one `Engine`: UDP, DoQ and DoH3 on the hickory server, TCP and
//! DoT on our own stream listener (see `stream`). `Https` listeners (DoH over TCP plus the UI)
//! belong to the web server and are skipped here.

mod end_guard;
mod handler;
mod listener;
mod response_meta;
mod stream;
mod udp_bind;
mod wire_answer;
mod wire_reply;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use hickory_server::Server;
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio_util::sync::CancellationToken;

use crate::config::{ListenerConfig, ListenerKind};
use crate::dns::Engine;
use crate::errors::ServerError;
use crate::metrics::MetricsRegistry;
use crate::metrics::labels::ListenerLabel;
use crate::tls::CertStore;
pub(crate) use end_guard::EndGuard;
use handler::Handler;
use listener::Listener;
use stream::StreamListener;
pub use udp_bind::UdpBind;
pub(crate) use wire_answer::WireAnswer;

/// Time allowed for a TLS handshake, for a DoQ or DoH3 client to stay idle, and for a stream
/// client to take a reply.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(5);
/// ALPN ids from RFC 7858 (DoT), RFC 9250 (DoQ) and RFC 9114 (HTTP/3).
const ALPN_DOT: &[u8] = b"dot";
const ALPN_DOQ: &[u8] = b"doq";
const ALPN_H3: &[u8] = b"h3";

pub struct DnsServer {
    listeners: Vec<Listener>,
    addrs: Vec<(ListenerKind, SocketAddr)>,
    fatal_tx: UnboundedSender<String>,
    fatal_rx: Option<UnboundedReceiver<String>>,
}

impl DnsServer {
    /// Start every DNS listener in `listeners` with the query log off.
    pub async fn spawn(
        engine: Arc<Engine>,
        listeners: &[ListenerConfig],
        certs: Arc<CertStore>,
    ) -> Result<DnsServer, ServerError> {
        Self::spawn_with_query_log(
            engine,
            listeners,
            certs,
            false,
            MetricsRegistry::new_shared(),
        )
        .await
    }

    /// Like `spawn`; with `query_log` set, each query logs one `info` line. Every query is
    /// counted in `metrics`.
    pub async fn spawn_with_query_log(
        engine: Arc<Engine>,
        listeners: &[ListenerConfig],
        certs: Arc<CertStore>,
        query_log: bool,
        metrics: Arc<MetricsRegistry>,
    ) -> Result<DnsServer, ServerError> {
        // One server task per listener, so each transport can be watched on its own.
        let (fatal_tx, fatal_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut out = DnsServer {
            listeners: Vec::new(),
            addrs: Vec::new(),
            fatal_tx: fatal_tx.clone(),
            fatal_rx: Some(fatal_rx),
        };
        let answer = Arc::new(WireAnswer::new(engine.clone(), query_log, metrics.clone()));
        for l in listeners {
            if matches!(l.kind, ListenerKind::Tcp | ListenerKind::Dot) {
                let tcp = TcpListener::bind(l.addr)
                    .await
                    .map_err(|source| ServerError::Bind {
                        kind: l.kind,
                        addr: l.addr,
                        source,
                    })?;
                let local = tcp.local_addr().map_err(|source| ServerError::Bind {
                    kind: l.kind,
                    addr: l.addr,
                    source,
                })?;
                let tls = (l.kind == ListenerKind::Dot).then(|| certs.server_config(&[ALPN_DOT]));
                let cancel = CancellationToken::new();
                let stream = StreamListener::new(
                    tcp,
                    tls,
                    answer.clone(),
                    cancel.clone(),
                    ListenerLabel::of(l.kind),
                );
                let task = tokio::spawn(Listener::supervise_stream(
                    stream,
                    l.kind,
                    local,
                    cancel.clone(),
                    fatal_tx.clone(),
                ));
                out.listeners.push(Listener::new(cancel, task));
                out.addrs.push((l.kind, local));
                continue;
            }
            let mut server = Server::new(Handler::new(
                engine.clone(),
                query_log,
                metrics.clone(),
                ListenerLabel::of(l.kind),
            ));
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
                    let sock = UdpBind::open(l.addr).map_err(bind)?;
                    let local = sock.local_addr().map_err(bind)?;
                    server.register_socket(sock);
                    local
                }
                ListenerKind::Tcp | ListenerKind::Dot | ListenerKind::Https => continue,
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
            };
            let cancel = server.shutdown_token().clone();
            let task = tokio::spawn(Listener::supervise(
                server,
                l.kind,
                bound,
                cancel.clone(),
                fatal_tx.clone(),
            ));
            out.listeners.push(Listener::new(cancel, task));
            out.addrs.push((l.kind, bound));
        }
        Ok(out)
    }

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
