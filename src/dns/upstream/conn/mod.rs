//! Pipelined connections to one TCP or TLS upstream.

mod forget;
mod io;
mod pipe;

use std::future::Future;
use std::sync::{Arc, Mutex};

use hickory_proto::op::{Message, Query};
use tokio::time::{Duration, Instant, timeout_at};

pub(in crate::dns::upstream) use io::Io;
use pipe::Pipe;

/// Up to `POOL_MAX` pipelined connections to one upstream. A query goes to the least busy
/// open connection; a new one opens only when every open one is full.
pub(in crate::dns::upstream) struct ConnPool {
    pipes: Mutex<Vec<Arc<Pipe>>>,
    /// Held while a connection opens, so a burst opens one, not one per query.
    opening: tokio::sync::Mutex<()>,
}

impl ConnPool {
    pub(in crate::dns::upstream) const POOL_MAX: usize = 2;
    pub(in crate::dns::upstream) const PIPELINE_MAX: usize = 32;

    pub(in crate::dns::upstream) fn new() -> ConnPool {
        ConnPool {
            pipes: Mutex::new(Vec::new()),
            opening: tokio::sync::Mutex::new(()),
        }
    }

    /// Ask `query` on a pooled connection within `limit`, connecting included; `open` makes
    /// a new stream when one is needed. A reused connection that turns out to be dead is
    /// replaced once for this query.
    pub(in crate::dns::upstream) async fn exchange<F, Fut>(
        &self,
        open: F,
        query: &Query,
        limit: Duration,
    ) -> std::io::Result<Message>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = std::io::Result<Box<dyn Io>>>,
    {
        let deadline = Instant::now() + limit;
        let (pipe, fresh) = Self::by(deadline, self.pick(&open)).await?;
        match pipe.ask_until(query, deadline).await {
            Err(e) if !fresh && pipe.is_closed() && e.kind() != std::io::ErrorKind::TimedOut => {
                curia::debug!("pooled upstream connection failed, reconnecting", { "error": e.to_string() });
                // Through `pick`, so the queries that shared the dead pipe share its replacement.
                let (pipe, _) = Self::by(deadline, self.pick(&open)).await?;
                pipe.ask_until(query, deadline).await
            }
            other => other,
        }
    }

    /// `work`, or a timeout error at `deadline`.
    async fn by<T>(
        deadline: Instant,
        work: impl Future<Output = std::io::Result<T>>,
    ) -> std::io::Result<T> {
        timeout_at(deadline, work)
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out"))?
    }

    /// The connection to use, and whether it was opened for this query.
    async fn pick<F, Fut>(&self, open: &F) -> std::io::Result<(Arc<Pipe>, bool)>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = std::io::Result<Box<dyn Io>>>,
    {
        if let Some(p) = self.usable() {
            return Ok((p, false));
        }
        let _opening = self.opening.lock().await;
        if let Some(p) = self.usable() {
            return Ok((p, false));
        }
        let io = open().await?;
        let pipe = Pipe::start(io);
        self.pipes.lock().unwrap().push(pipe.clone());
        Ok((pipe, true))
    }

    /// The least busy open connection, unless all are full and there is room for another.
    fn usable(&self) -> Option<Arc<Pipe>> {
        let mut pipes = self.pipes.lock().unwrap();
        pipes.retain(|p| !p.is_closed());
        let best = pipes.iter().min_by_key(|p| p.pending())?.clone();
        if best.pending() < Self::PIPELINE_MAX || pipes.len() >= Self::POOL_MAX {
            Some(best)
        } else {
            None
        }
    }
}
