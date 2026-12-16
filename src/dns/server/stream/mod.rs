//! DNS over TCP and DoT, served by our own accept loop so that the queries on one client
//! connection are answered at the same time, not one after another.

mod conn;

use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

use super::CLIENT_TIMEOUT;
use crate::dns::WireAnswer;
use conn::StreamConn;

pub(super) struct StreamListener {
    tcp: TcpListener,
    tls: Option<Arc<rustls::ServerConfig>>,
    answer: Arc<WireAnswer>,
    cancel: CancellationToken,
}

impl StreamListener {
    /// Open client connections per listener; accepting waits at the limit.
    pub(super) const STREAM_CONNS_MAX: usize = 256;
    /// A connection with nothing in flight and no new query for this long is closed.
    pub(super) const STREAM_IDLE: Duration = Duration::from_secs(30);
    /// Pause after a failed accept, so a lasting error (out of file handles) can neither spin
    /// nor write more than one log line a second.
    const ACCEPT_RETRY: Duration = Duration::from_secs(1);

    pub(super) fn new(
        tcp: TcpListener,
        tls: Option<Arc<rustls::ServerConfig>>,
        answer: Arc<WireAnswer>,
        cancel: CancellationToken,
    ) -> StreamListener {
        StreamListener {
            tcp,
            tls,
            answer,
            cancel,
        }
    }

    /// Accept until the cancel token fires. A failed accept is logged and retried, so the
    /// loop ends only on shutdown; dropping the future closes every client connection.
    pub(super) async fn run(self) {
        let slots = Arc::new(Semaphore::new(Self::STREAM_CONNS_MAX));
        let mut conns = JoinSet::new();
        let acceptor = self.tls.clone().map(TlsAcceptor::from);
        loop {
            let slot = tokio::select! {
                s = slots.clone().acquire_owned() => s.expect("the semaphore is never closed"),
                _ = self.cancel.cancelled() => return,
            };
            let (tcp, peer) = tokio::select! {
                got = self.tcp.accept() => match got {
                    Ok(pair) => pair,
                    Err(e) => {
                        curia::warn!("stream accept failed", { "error": e.to_string() });
                        tokio::time::sleep(Self::ACCEPT_RETRY).await;
                        continue;
                    }
                },
                _ = self.cancel.cancelled() => return,
            };
            let conn = StreamConn::new(self.answer.clone(), peer, self.cancel.child_token());
            let acceptor = acceptor.clone();
            conns.spawn(async move {
                let _slot = slot;
                match acceptor {
                    None => conn.serve(tcp).await,
                    Some(acceptor) => {
                        match tokio::time::timeout(CLIENT_TIMEOUT, acceptor.accept(tcp)).await {
                            Ok(Ok(tls)) => conn.serve(tls).await,
                            Ok(Err(e)) => curia::debug!("DoT handshake failed", {
                                "client": peer.to_string(),
                                "error": e.to_string()
                            }),
                            Err(_) => curia::debug!("DoT handshake timed out", { "client": peer.to_string() }),
                        }
                    }
                }
            });
            while conns.try_join_next().is_some() {}
        }
    }
}
