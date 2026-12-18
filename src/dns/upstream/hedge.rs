use std::sync::Arc;
use std::time::Duration;

use hickory_proto::op::{Message, Query, ResponseCode};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep_until};

use super::{Member, UpstreamPools};
use crate::config::Upstream;
use crate::metrics::labels::UpstreamResult;

/// One forwarded query raced over a pool's members: the next member starts when the ones
/// running have not answered within `HEDGE_DELAY`, or at once when one fails.
pub(super) struct Hedge;

impl Hedge {
    pub(super) const HEDGE_DELAY: Duration = Duration::from_millis(200);
    pub(super) const FORWARD_DEADLINE: Duration = Duration::from_secs(3);

    /// The first good reply and the upstream that gave it. A reply with SERVFAIL or REFUSED
    /// counts as a failed attempt; if every attempt ended that way, the last such reply.
    /// Else the last error text.
    pub(super) async fn race(
        pools: Arc<UpstreamPools>,
        order: Vec<Arc<Member>>,
        query: &Query,
        pool: &str,
    ) -> Result<(Message, Upstream), String> {
        let deadline = Instant::now() + Self::FORWARD_DEADLINE;
        let mut running = JoinSet::new();
        let mut next = 0;
        let mut next_hedge = Instant::now();
        let mut last = "no upstreams configured".to_string();
        let mut refused: Option<(Message, Upstream)> = None;

        loop {
            if running.is_empty() && next >= order.len() {
                break;
            }
            let can_start = next < order.len();
            tokio::select! {
                _ = sleep_until(deadline) => {
                    last = format!("no reply within {} ms", Self::FORWARD_DEADLINE.as_millis());
                    break;
                }
                _ = sleep_until(next_hedge), if can_start => {
                    Self::start(&mut running, &pools, &order, next, query);
                    next += 1;
                    next_hedge = Instant::now() + Self::HEDGE_DELAY;
                }
                Some(done) = running.join_next() => {
                    let Ok((idx, elapsed, result)) = done else { continue };
                    let up = &order[idx].upstream;
                    let outcome = match &result {
                        Ok(msg) => match msg.metadata.response_code {
                            ResponseCode::ServFail => UpstreamResult::ServFail,
                            ResponseCode::Refused => UpstreamResult::Refused,
                            _ => UpstreamResult::Ok,
                        },
                        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => UpstreamResult::Timeout,
                        Err(_) => UpstreamResult::Error,
                    };
                    pools
                        .metrics()
                        .upstream(pool, &order[idx].addr_text, outcome, elapsed);
                    match result {
                        Ok(msg) if Self::is_good(&msg) => return Ok((msg, up.clone())),
                        Ok(msg) => {
                            let code = msg.metadata.response_code.to_string();
                            pools.log.attempt_failed(pool, up, &code, elapsed);
                            last = format!("{}: {code}", up.addr);
                            refused = Some((msg, up.clone()));
                        }
                        Err(e) => {
                            pools.log.attempt_failed(pool, up, &e.to_string(), elapsed);
                            last = format!("{}: {e}", up.addr);
                        }
                    }
                    next_hedge = Instant::now();
                }
            }
        }
        refused.ok_or(last)
    }

    fn is_good(msg: &Message) -> bool {
        Self::is_good_code(msg.metadata.response_code)
    }

    /// Every reply code but SERVFAIL and REFUSED.
    pub(super) fn is_good_code(code: ResponseCode) -> bool {
        !matches!(code, ResponseCode::ServFail | ResponseCode::Refused)
    }

    fn start(
        running: &mut JoinSet<(usize, Duration, std::io::Result<Message>)>,
        pools: &Arc<UpstreamPools>,
        order: &[Arc<Member>],
        idx: usize,
        query: &Query,
    ) {
        let (pools, member, query) = (pools.clone(), order[idx].clone(), query.clone());
        running.spawn(async move {
            let started = Instant::now();
            let result = pools.exchange(&member, &query).await;
            (idx, started.elapsed(), result)
        });
    }
}
