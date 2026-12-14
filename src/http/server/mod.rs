//! TLS front end for the HTTPS listener: HTTP/1.1 and HTTP/2 (ALPN) over the shared certificate.

mod peer;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder;
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tower::Service;

use crate::config::ListenerKind;
use crate::errors::ServerError;
use crate::tls::CertStore;
use peer::Peer;

/// Time allowed for a TLS handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

pub struct HttpServer {
    addr: SocketAddr,
    accept: JoinHandle<()>,
}

impl HttpServer {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Resolves when the accept task ends. It only ends when something went wrong.
    pub async fn ended(&mut self) -> Result<(), tokio::task::JoinError> {
        (&mut self.accept).await
    }

    pub async fn spawn(
        addr: SocketAddr,
        app: Router,
        certs: Arc<CertStore>,
    ) -> Result<HttpServer, ServerError> {
        let listener = Self::bind(addr).await?;
        Self::spawn_bound(listener, app, certs)
    }

    /// Bind the TCP port. Split from `spawn` so the bound address is known before the app is built.
    pub async fn bind(addr: SocketAddr) -> Result<TcpListener, ServerError> {
        TcpListener::bind(addr)
            .await
            .map_err(|source| ServerError::Bind {
                kind: ListenerKind::Https,
                addr,
                source,
            })
    }

    /// Serve `app` over TLS on a listener from `bind`.
    pub fn spawn_bound(
        listener: TcpListener,
        app: Router,
        certs: Arc<CertStore>,
    ) -> Result<HttpServer, ServerError> {
        let local = listener.local_addr().map_err(|source| ServerError::Bind {
            kind: ListenerKind::Https,
            addr: SocketAddr::from(([0, 0, 0, 0], 0)),
            source,
        })?;
        let acceptor = TlsAcceptor::from(certs.server_config(&[b"h2", b"http/1.1"]));
        let accept = tokio::spawn(Self::accept_loop(listener, acceptor, app));
        Ok(HttpServer {
            addr: local,
            accept,
        })
    }

    async fn accept_loop(listener: TcpListener, acceptor: TlsAcceptor, app: Router) {
        // The router is built once; each connection only gets a cheap handle that adds the peer.
        let mut make = app.into_make_service_with_connect_info::<SocketAddr>();
        loop {
            let (tcp, peer) = match listener.accept().await {
                Ok(x) => x,
                Err(error) => {
                    // Usually out of file handles; back off instead of spinning.
                    curia::warn!("HTTPS accept failed", { "error": error.to_string() });
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let acceptor = acceptor.clone();
            // The login limiter needs the peer address.
            let Ok(service) = make.call(Peer(peer)).await;
            let service = TowerToHyperService::new(service);
            tokio::spawn(async move {
                let tls = match tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(tcp)).await
                {
                    Ok(Ok(tls)) => tls,
                    Ok(Err(error)) => {
                        curia::debug!("TLS handshake failed", {
                            "error": error.to_string(),
                            "peer": peer.to_string(),
                        });
                        return;
                    }
                    Err(_) => {
                        curia::debug!("TLS handshake timed out", { "peer": peer.to_string() });
                        return;
                    }
                };
                let served = Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(tls), service)
                    .await;
                if let Err(error) = served {
                    curia::debug!("HTTPS connection ended with an error", {
                        "error": error.to_string(),
                        "peer": peer.to_string(),
                    });
                }
            });
        }
    }
}

/// Stops accepting new connections; connections already open finish on their own.
impl Drop for HttpServer {
    fn drop(&mut self) {
        self.accept.abort();
    }
}
