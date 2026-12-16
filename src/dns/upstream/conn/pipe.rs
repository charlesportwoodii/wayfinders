use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::BytesMut;
use hickory_proto::op::{Message, Query};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::oneshot;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::forget::Forget;
use super::io::Io;
use crate::dns::Frame;
use crate::dns::upstream::exchange::UpstreamExchange;

type Waiter = (Query, oneshot::Sender<io::Result<Message>>);

/// One TCP or TLS connection to an upstream that carries many queries at once. Replies are
/// matched to their query by ID, in any order.
pub(in crate::dns::upstream) struct Pipe {
    writer: tokio::sync::Mutex<WriteHalf<Box<dyn Io>>>,
    pending: Mutex<HashMap<u16, Waiter>>,
    closed: AtomicBool,
    /// When the reader last got bytes from the upstream.
    last_read: Mutex<Instant>,
    /// Stops the reader when the pipe is found stuck.
    stop: CancellationToken,
}

impl Pipe {
    /// A timed-out query proves a pipe stuck only if it waited at least this long on it.
    const STUCK_AFTER: Duration = Duration::from_millis(500);
    /// A connection with nothing pending for this long is closed.
    pub(in crate::dns::upstream) const IDLE_LIFE: Duration = Duration::from_secs(60);

    /// Wrap an open stream and start its reader task.
    pub(in crate::dns::upstream) fn start(io: Box<dyn Io>) -> Arc<Pipe> {
        let (rd, wr) = tokio::io::split(io);
        let pipe = Arc::new(Pipe {
            writer: tokio::sync::Mutex::new(wr),
            pending: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
            last_read: Mutex::new(Instant::now()),
            stop: CancellationToken::new(),
        });
        tokio::spawn(Self::read_loop(pipe.clone(), rd));
        pipe
    }

    pub(in crate::dns::upstream) fn pending(&self) -> usize {
        self.pending.lock().unwrap().len()
    }

    /// Drop a query that nobody waits for any more.
    pub(super) fn forget(&self, id: u16) {
        self.pending.lock().unwrap().remove(&id);
    }

    pub(in crate::dns::upstream) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Like `ask`, but give up at `deadline`. A query that times out with nothing read from
    /// the upstream since it was sent means the connection is stuck: it is closed, so the next
    /// query opens a new one.
    pub(in crate::dns::upstream) async fn ask_until(
        &self,
        query: &Query,
        deadline: Instant,
    ) -> io::Result<Message> {
        let sent = Instant::now();
        match tokio::time::timeout_at(deadline, self.ask(query)).await {
            Ok(reply) => reply,
            Err(_) => {
                if sent.elapsed() >= Self::STUCK_AFTER && *self.last_read.lock().unwrap() < sent {
                    self.fail_all(&io::Error::new(
                        io::ErrorKind::TimedOut,
                        "upstream connection stopped answering",
                    ));
                    self.stop.cancel();
                }
                Err(io::Error::new(io::ErrorKind::TimedOut, "timed out"))
            }
        }
    }

    /// Send one query and wait for its reply.
    pub(in crate::dns::upstream) async fn ask(&self, query: &Query) -> io::Result<Message> {
        if self.is_closed() {
            return Err(Self::gone());
        }
        let (tx, rx) = oneshot::channel();
        let mut msg = Message::query();
        msg.metadata.recursion_desired = true;
        msg.add_query(query.clone());
        {
            let mut pending = self.pending.lock().unwrap();
            while pending.contains_key(&msg.metadata.id) {
                msg.metadata.id = Message::query().metadata.id;
            }
            pending.insert(msg.metadata.id, (query.clone(), tx));
        }
        let _forget = Forget::new(self, msg.metadata.id);
        let bytes = msg.to_vec().map_err(|e| io::Error::other(e.to_string()))?;
        let frame = Frame::wrap(&bytes)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "query too long"))?;
        let written = {
            let mut w = self.writer.lock().await;
            match w.write_all(&frame).await {
                Ok(()) => w.flush().await,
                Err(e) => Err(e),
            }
        };
        if let Err(e) = written {
            self.fail_all(&e);
            return Err(e);
        }
        rx.await.unwrap_or_else(|_| Err(Self::gone()))
    }

    /// Read length-prefixed replies until EOF, an error, a stop, or `IDLE_LIFE` with nothing
    /// pending.
    /// `read_buf` is cancel-safe, so the idle timer never cuts a frame in half.
    async fn read_loop(pipe: Arc<Pipe>, mut rd: ReadHalf<Box<dyn Io>>) {
        let mut buf = BytesMut::with_capacity(4096);
        loop {
            while let Some(frame) = Frame::take(&mut buf) {
                match Message::from_vec(&frame) {
                    Ok(m) => pipe.deliver(m),
                    Err(e) => {
                        pipe.fail_all(&io::Error::new(io::ErrorKind::InvalidData, e.to_string()));
                        return;
                    }
                }
            }
            tokio::select! {
                got = rd.read_buf(&mut buf) => match got {
                    Ok(0) => {
                        pipe.fail_all(&io::Error::new(io::ErrorKind::UnexpectedEof, "upstream closed the connection"));
                        return;
                    }
                    Ok(_) => *pipe.last_read.lock().unwrap() = Instant::now(),
                    Err(e) => {
                        pipe.fail_all(&e);
                        return;
                    }
                },
                _ = pipe.stop.cancelled() => return,
                _ = tokio::time::sleep(Self::IDLE_LIFE) => {
                    if pipe.pending() == 0 {
                        pipe.closed.store(true, Ordering::Release);
                        return;
                    }
                }
            }
        }
    }

    /// Hand a reply to its waiter. A reply to another question fails that waiter.
    fn deliver(&self, m: Message) {
        let id = m.metadata.id;
        let Some((query, tx)) = self.pending.lock().unwrap().remove(&id) else {
            return;
        };
        let out = if UpstreamExchange::is_reply_to(&m, id, &query) {
            Ok(m)
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "reply does not match the question",
            ))
        };
        let _ = tx.send(out);
    }

    /// Close the pipe and fail every query still waiting on it.
    fn fail_all(&self, e: &io::Error) {
        self.closed.store(true, Ordering::Release);
        let waiters: Vec<Waiter> = self
            .pending
            .lock()
            .unwrap()
            .drain()
            .map(|(_, w)| w)
            .collect();
        for (_, tx) in waiters {
            let _ = tx.send(Err(io::Error::new(e.kind(), e.to_string())));
        }
    }

    fn gone() -> io::Error {
        io::Error::new(io::ErrorKind::BrokenPipe, "upstream connection closed")
    }
}
