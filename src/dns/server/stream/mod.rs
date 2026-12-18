//! DNS over TCP and DoT, served by our own accept loop so that the queries on one client
//! connection are answered at the same time, not one after another.

mod conn;
mod stream_gauge;

use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

use super::CLIENT_TIMEOUT;
use crate::dns::WireAnswer;
use crate::metrics::labels::{DropReason, ListenerLabel};
use conn::StreamConn;
use stream_gauge::StreamGauge;

pub(super) struct StreamListener {
    tcp: TcpListener,
    tls: Option<Arc<rustls::ServerConfig>>,
    answer: Arc<WireAnswer>,
    cancel: CancellationToken,
    listener: ListenerLabel,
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
        listener: ListenerLabel,
    ) -> StreamListener {
        StreamListener {
            tcp,
            tls,
            answer,
            cancel,
            listener,
        }
    }

    /// Accept until the cancel token fires. A failed accept is logged and retried, so the
    /// loop ends only on shutdown; dropping the future closes every client connection.
    pub(super) async fn run(self) {
        let slots = Arc::new(Semaphore::new(Self::STREAM_CONNS_MAX));
        let mut conns = JoinSet::new();
        let acceptor = self.tls.clone().map(TlsAcceptor::from);
        let metrics = self.answer.metrics().clone();
        loop {
            if slots.available_permits() == 0 {
                metrics.dropped(self.listener, DropReason::StreamSlotsFull);
            }
            let slot = tokio::select! {
                s = slots.clone().acquire_owned() => s.expect("the semaphore is never closed"),
                _ = self.cancel.cancelled() => return,
            };
            let (tcp, peer) = tokio::select! {
                got = self.tcp.accept() => match got {
                    Ok(pair) => pair,
                    Err(e) => {
                        metrics.dropped(self.listener, DropReason::AcceptFailed);
                        curia::warn!("stream accept failed", { "error": e.to_string() });
                        tokio::time::sleep(Self::ACCEPT_RETRY).await;
                        continue;
                    }
                },
                _ = self.cancel.cancelled() => return,
            };
            let conn = StreamConn::new(
                self.answer.clone(),
                peer,
                self.cancel.child_token(),
                self.listener,
            );
            let acceptor = acceptor.clone();
            // Counted before the spawn, so a task dropped before its first poll still gives
            // its count back.
            let open = StreamGauge::new(metrics.clone(), self.listener);
            conns.spawn(async move {
                let _slot = slot;
                let _open = open;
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
