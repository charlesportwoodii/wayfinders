use std::net::SocketAddr;
use std::sync::Arc;

use bytes::BytesMut;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use super::super::CLIENT_TIMEOUT;
use super::StreamListener;
use crate::dns::{Frame, WireAnswer};
use crate::metrics::labels::{DropReason, ListenerLabel};

/// One client connection on a DoT or TCP listener. Each query is answered in its own task,
/// and replies are written in the order they finish.
pub(super) struct StreamConn {
    answer: Arc<WireAnswer>,
    peer: SocketAddr,
    cancel: CancellationToken,
    listener: ListenerLabel,
}

impl StreamConn {
    /// Queries one connection may have in flight; reading pauses at the limit.
    pub(super) const CONN_INFLIGHT_MAX: usize = 32;
    /// A reply the client does not take within this long closes the connection.
    const WRITE_TIMEOUT: std::time::Duration = CLIENT_TIMEOUT;

    pub(super) fn new(
        answer: Arc<WireAnswer>,
        peer: SocketAddr,
        cancel: CancellationToken,
        listener: ListenerLabel,
    ) -> StreamConn {
        StreamConn {
            answer,
            peer,
            cancel,
            listener,
        }
    }

    /// Serve until the client closes, sends a frame that is not a DNS message, stays idle for
    /// `StreamListener::STREAM_IDLE`, or the listener stops.
    pub(super) async fn serve<S>(self, stream: S)
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (mut rd, mut wr) = tokio::io::split(stream);
        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(Self::CONN_INFLIGHT_MAX);
        // Cancelled by a frame that is not a DNS message, or by a client that stops reading.
        let bad = CancellationToken::new();
        let stalled = bad.clone();
        let mut writer = tokio::spawn(async move {
            while let Some(frame) = rx.recv().await {
                let sent = tokio::time::timeout(Self::WRITE_TIMEOUT, async {
                    wr.write_all(&frame).await?;
                    wr.flush().await
                })
                .await;
                if !matches!(sent, Ok(Ok(()))) {
                    stalled.cancel();
                    return;
                }
            }
        });
        let inflight = Arc::new(Semaphore::new(Self::CONN_INFLIGHT_MAX));
        let mut queries = JoinSet::new();
        let mut buf = BytesMut::with_capacity(1024);

        loop {
            while let Some(wire) = Frame::take(&mut buf) {
                let permit = tokio::select! {
                    p = inflight.clone().acquire_owned() => p.expect("the semaphore is never closed"),
                    _ = bad.cancelled() => return writer.abort(),
                    _ = self.cancel.cancelled() => return writer.abort(),
                };
                let (answer, tx, bad, peer, listener) = (
                    self.answer.clone(),
                    tx.clone(),
                    bad.clone(),
                    self.peer,
                    self.listener,
                );
                queries.spawn(async move {
                    let _permit = permit;
                    match answer.answer(&wire, Some(peer), listener).await {
                        Some(reply) => match Frame::wrap(&reply.bytes) {
                            Some(frame) => {
                                let _ = tx.send(frame).await;
                            }
                            None => {
                                answer.metrics().dropped(listener, DropReason::TooLong);
                                curia::warn!("DNS reply too long for a stream", {
                                    "client": peer.to_string(),
                                    "bytes": reply.bytes.len() as u64
                                })
                            }
                        },
                        None => bad.cancel(),
                    }
                });
            }
            let idle = queries.is_empty();
            tokio::select! {
                got = rd.read_buf(&mut buf) => match got {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                },
                Some(_) = queries.join_next() => {}
                _ = tokio::time::sleep(StreamListener::STREAM_IDLE), if idle => break,
                _ = bad.cancelled() => {
                    curia::debug!("closing a stream client that sent a bad message or stopped reading", { "client": self.peer.to_string() });
                    return writer.abort();
                }
                _ = self.cancel.cancelled() => return writer.abort(),
            }
        }

        // The client stopped sending: finish what it asked, then close.
        while queries.join_next().await.is_some() {}
        drop(tx);
        tokio::select! {
            _ = &mut writer => {}
            _ = self.cancel.cancelled() => writer.abort(),
        }
    }
}
