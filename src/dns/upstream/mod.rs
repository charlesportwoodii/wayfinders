//! The real `Forwarder`: ordered upstream pools, one shared cache.
//!
//! Each upstream is a plain UDP, TCP or TLS exchange built on the hickory wire format. A pool
//! races its healthy upstreams in listed order (see `hedge`). The health probe (see `health`)
//! flips the `healthy` flag; if no upstream in a pool is healthy, every upstream is raced.

mod conn;
mod exchange;
mod forward_log;
mod hedge;
mod member;
mod state;

use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use arc_swap::ArcSwap;
use async_trait::async_trait;
use hickory_proto::op::{Message, Query};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_rustls::TlsConnector;

use super::cache::{Cache, CacheHit};
use super::engine::{Forwarded, Forwarder, PoolId};
use super::health::HealthProber;
use crate::config::{Protocol, SharedConfig, Upstream};
use crate::errors::ForwardError;
use crate::metrics::MetricsRegistry;
use crate::metrics::labels::CacheResult;
use crate::tls::RingProvider;
use conn::Io;
use exchange::UpstreamExchange;
pub use forward_log::ForwardLog;
use hedge::Hedge;
pub(crate) use member::Member;
pub(crate) use state::State;

/// Time one upstream gets to answer one query.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(2);

pub struct UpstreamPools {
    state: ArcSwap<State>,
    cache: Cache,
    /// Trust roots for TLS upstreams; `None` means the bundled web roots.
    roots: Option<RootCertStore>,
    tls: OnceLock<Arc<ClientConfig>>,
    log: ForwardLog,
    /// The shared config in force, so a snapshot change that leaves it alone keeps the cache.
    shared: Mutex<SharedConfig>,
    /// This value's own `Arc`, so a forward can hand work to spawned tasks.
    this: Weak<UpstreamPools>,
    metrics: ArcSwap<MetricsRegistry>,
}

impl UpstreamPools {
    /// With a stale answer at hand, a forward that takes longer than this answers stale.
    pub const CLIENT_RESPONSE_TIMER: Duration = Duration::from_millis(1800);
    /// A successful forward slower than this is logged.
    pub const SLOW_FORWARD: Duration = Duration::from_secs(1);

    pub fn new(shared: &SharedConfig) -> Arc<UpstreamPools> {
        Self::build(shared, None)
    }

    /// Like `new`, but TLS upstreams are verified against `roots` only.
    pub fn with_tls_roots(shared: &SharedConfig, roots: RootCertStore) -> Arc<UpstreamPools> {
        Self::build(shared, Some(roots))
    }

    fn build(shared: &SharedConfig, roots: Option<RootCertStore>) -> Arc<UpstreamPools> {
        Arc::new_cyclic(|this| UpstreamPools {
            state: ArcSwap::from_pointee(State::new(shared, &State::default())),
            cache: Cache::new(shared.cache.size, shared.cache.max_ttl),
            roots,
            tls: OnceLock::new(),
            log: ForwardLog::new(ForwardLog::LOG_EVERY),
            shared: Mutex::new(shared.clone()),
            this: this.clone(),
            metrics: ArcSwap::new(MetricsRegistry::new_shared()),
        })
    }

    /// Swap in new pools and empty the cache. Queries in flight finish on the old pools. The
    /// same shared config again (a zone or override edit) changes nothing.
    pub fn reconfigure(&self, shared: &SharedConfig) {
        {
            let mut current = self.shared.lock().unwrap();
            if *current == *shared {
                return;
            }
            *current = shared.clone();
        }
        let next = State::new(shared, &self.state.load());
        self.metrics.load().relabel_upstreams(&next.metric_keys());
        self.state.store(Arc::new(next));
        self.cache.reset(shared.cache.size, shared.cache.max_ttl);
    }

    /// Count cache lookups, upstream attempts and upstream health in `metrics` from now on.
    pub fn attach_metrics(&self, metrics: Arc<MetricsRegistry>) {
        metrics.relabel_upstreams(&self.state.load().metric_keys());
        self.metrics.store(metrics);
    }

    pub(in crate::dns) fn metrics(&self) -> arc_swap::Guard<Arc<MetricsRegistry>> {
        self.metrics.load()
    }

    /// Run the health probe every `interval` until the handle is aborted or the pools drop.
    pub fn spawn_health(self: &Arc<Self>, interval: Duration) -> JoinHandle<()> {
        tokio::spawn(HealthProber::run(Arc::downgrade(self), interval))
    }

    /// Answers held in the cache now.
    pub fn cache_entries(&self) -> u64 {
        self.cache.entries()
    }

    /// Every upstream with its current health, for the status page.
    pub fn health(&self) -> Vec<(Upstream, bool)> {
        self.state
            .load()
            .all
            .iter()
            .map(|m| (m.upstream.clone(), m.healthy.load(Ordering::Relaxed)))
            .collect()
    }

    pub(in crate::dns) fn state(&self) -> Arc<State> {
        self.state.load_full()
    }

    fn tls_config(&self) -> Arc<ClientConfig> {
        self.tls
            .get_or_init(|| {
                let roots = self.roots.clone().unwrap_or_else(|| RootCertStore {
                    roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
                });
                let cfg = ClientConfig::builder_with_provider(Arc::new(RingProvider::provider()))
                    .with_safe_default_protocol_versions()
                    .expect("ring supports the default protocol versions")
                    .with_root_certificates(roots)
                    .with_no_client_auth();
                Arc::new(cfg)
            })
            .clone()
    }

    /// A new stream to a TCP or TLS upstream.
    async fn connect(&self, up: &Upstream) -> io::Result<Box<dyn Io>> {
        let tcp = TcpStream::connect(up.addr).await?;
        match up.protocol {
            Protocol::Tls => {
                let name = up
                    .tls_name
                    .clone()
                    .unwrap_or_else(|| up.addr.ip().to_string());
                let name = ServerName::try_from(name)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
                let tls = TlsConnector::from(self.tls_config())
                    .connect(name, tcp)
                    .await?;
                Ok(Box::new(tls))
            }
            _ => Ok(Box::new(tcp)),
        }
    }

    /// Race the pool, store a good answer, and log a failed or slow forward.
    async fn race_and_store(
        me: Arc<UpstreamPools>,
        order: Vec<Arc<Member>>,
        query: Query,
        pool: String,
    ) -> Result<Forwarded, String> {
        let started = Instant::now();
        let generation = me.cache.generation();
        match Hedge::race(me.clone(), order, &query, &pool).await {
            Ok((msg, up)) => {
                let elapsed = started.elapsed();
                if elapsed > Self::SLOW_FORWARD {
                    me.log.forward_slow(&pool, &up, elapsed);
                }
                let mut f = Forwarded {
                    rcode: msg.metadata.response_code,
                    answers: msg.answers,
                    authority: msg.authorities,
                };
                me.cache.cap(&mut f);
                me.cache.put_if_current(generation, &query, &f);
                if !Hedge::is_good_code(f.rcode) {
                    me.cache.mark_failed(&query);
                }
                Ok(f)
            }
            Err(last) => {
                me.log.forward_failed(&pool, &last, started.elapsed());
                me.cache.mark_failed(&query);
                Err(last)
            }
        }
    }

    /// One query to one upstream.
    pub(in crate::dns) async fn exchange(&self, m: &Member, query: &Query) -> io::Result<Message> {
        let up = &m.upstream;
        if matches!(up.protocol, Protocol::Tcp | Protocol::Tls) {
            // The pool applies the limit itself, so it can tell a stuck connection apart.
            return m
                .conns
                .exchange(|| self.connect(up), query, ATTEMPT_TIMEOUT)
                .await;
        }
        let work = async {
            let mut msg = Message::query();
            msg.metadata.recursion_desired = true;
            msg.add_query(query.clone());
            let id = msg.metadata.id;
            let bytes = msg.to_vec().map_err(|e| io::Error::other(e.to_string()))?;
            let r = UpstreamExchange::udp(up, &bytes, id, query).await?;
            if r.metadata.truncation {
                let tcp = TcpStream::connect(up.addr).await?;
                UpstreamExchange::stream(tcp, &bytes, id, query).await
            } else {
                Ok(r)
            }
        };
        tokio::time::timeout(ATTEMPT_TIMEOUT, work)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "timed out"))?
    }
}

#[async_trait]
impl Forwarder for UpstreamPools {
    async fn forward(&self, pool: &PoolId, query: &Query) -> Result<Forwarded, ForwardError> {
        let metrics = self.metrics.load();
        let stale = match self.cache.get(query) {
            Some(CacheHit::Fresh(hit)) => {
                metrics.cache(CacheResult::Fresh);
                return Ok(hit);
            }
            Some(CacheHit::Stale(old)) => {
                metrics.cache(CacheResult::Stale);
                Some(old)
            }
            None => {
                metrics.cache(CacheResult::Miss);
                None
            }
        };
        let state = self.state();
        let members = state.members(pool)?;
        let healthy: Vec<Arc<Member>> = members
            .iter()
            .filter(|m| m.healthy.load(Ordering::Relaxed))
            .cloned()
            .collect();
        let order = if healthy.is_empty() {
            members.clone()
        } else {
            healthy
        };
        let Some(me) = self.this.upgrade() else {
            return Err(ForwardError::Failed(
                "upstream pools are shutting down".into(),
            ));
        };
        let label = pool.label();
        let race = Self::race_and_store(me, order, query.clone(), label.clone());

        let Some(old) = stale else {
            return race.await.map_err(ForwardError::Failed);
        };
        if self.cache.refresh_held(query) {
            self.log.served_stale(&label, query.name());
            return Ok(old);
        }
        // The race runs on its own task, so it still stores its answer if the timer wins.
        let mut race = tokio::spawn(race);
        tokio::select! {
            done = &mut race => {
                if let Ok(Ok(f)) = done
                    && Hedge::is_good_code(f.rcode)
                {
                    return Ok(f);
                }
            }
            _ = tokio::time::sleep(Self::CLIENT_RESPONSE_TIMER) => {}
        }
        self.log.served_stale(&label, query.name());
        Ok(old)
    }
}
