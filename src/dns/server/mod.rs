//! DNS listeners: UDP, TCP, DoT, DoQ and DoH3 over the hickory server, all feeding one `Engine`.
//! `Https` listeners (DoH over TCP plus the UI) belong to the web server and are skipped here.

mod end_guard;
mod handler;
mod listener;
mod response_meta;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use hickory_server::Server;
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::config::{ListenerConfig, ListenerKind};
use crate::dns::Engine;
use crate::errors::ServerError;
use crate::tls::CertStore;
pub(crate) use end_guard::EndGuard;
use handler::Handler;
use listener::Listener;
pub(crate) use response_meta::ResponseMeta;

/// Idle time before a TCP or TLS client is dropped, and time allowed for a handshake.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(5);
/// Replies queued per TCP connection.
const TCP_REPLY_BUFFER: usize = 32;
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
        Self::spawn_with_query_log(engine, listeners, certs, false).await
    }

    /// Like `spawn`; with `query_log` set, each query logs one `info` line.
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
            let mut server = Server::new(Handler::new(engine.clone(), query_log));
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
