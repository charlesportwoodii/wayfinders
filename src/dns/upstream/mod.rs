//! The real `Forwarder`: ordered upstream pools, one shared cache.
//!
//! Each upstream is a plain UDP, TCP or TLS exchange built on the hickory wire format. A pool
//! walks its healthy upstreams in listed order. The health probe (see `health`) flips the
//! `healthy` flag; if no upstream in a pool is healthy, every upstream is tried in order.

mod exchange;
mod idle;
mod member;
mod state;

use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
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

use super::cache::Cache;
use super::engine::{Forwarded, Forwarder, PoolId};
use super::health::HealthProber;
use crate::config::{Protocol, SharedConfig, Upstream};
use crate::errors::ForwardError;
use crate::tls::RingProvider;
use exchange::UpstreamExchange;
use idle::{Idle, Io};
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
}

impl UpstreamPools {
    pub fn new(shared: &SharedConfig) -> Arc<UpstreamPools> {
        Self::build(shared, None)
    }

    /// Like `new`, but TLS upstreams are verified against `roots` only.
    pub fn with_tls_roots(shared: &SharedConfig, roots: RootCertStore) -> Arc<UpstreamPools> {
        Self::build(shared, Some(roots))
    }

    fn build(shared: &SharedConfig, roots: Option<RootCertStore>) -> Arc<UpstreamPools> {
        Arc::new(UpstreamPools {
            state: ArcSwap::from_pointee(State::new(shared, &State::default())),
            cache: Cache::new(shared.cache.size, shared.cache.max_ttl),
            roots,
            tls: OnceLock::new(),
        })
    }

    /// Swap in new pools and empty the cache. Queries in flight finish on the old pools.
    pub fn reconfigure(&self, shared: &SharedConfig) {
        let next = State::new(shared, &self.state.load());
        self.state.store(Arc::new(next));
        self.cache.reset(shared.cache.size, shared.cache.max_ttl);
    }

    /// Run the health probe every `interval` until the handle is aborted or the pools drop.
    pub fn spawn_health(self: &Arc<Self>, interval: Duration) -> JoinHandle<()> {
        tokio::spawn(HealthProber::run(Arc::downgrade(self), interval))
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

    /// Send on the kept stream; on any error drop it and reconnect once for this query.
    async fn reuse_exchange(
        &self,
        m: &Member,
        bytes: &[u8],
        id: u16,
        query: &Query,
    ) -> io::Result<Message> {
        let kept = m
            .idle
            .lock()
            .await
            .take()
            .filter(|i| i.since.elapsed() < Idle::LIFE);
        if let Some(mut idle) = kept {
            match UpstreamExchange::stream(&mut idle.io, bytes, id, query).await {
                Ok(r) => {
                    idle.since = Instant::now();
                    *m.idle.lock().await = Some(idle);
                    return Ok(r);
                }
                Err(e) => {
                    curia::debug!("kept stream failed, reconnecting", {
                        "addr": m.upstream.addr.to_string(),
                        "error": e.to_string()
                    })
                }
            }
        }
        let mut io = self.connect(&m.upstream).await?;
        let r = UpstreamExchange::stream(&mut io, bytes, id, query).await?;
        *m.idle.lock().await = Some(Idle::new(io));
        Ok(r)
    }

    /// One query to one upstream.
    pub(in crate::dns) async fn exchange(&self, m: &Member, query: &Query) -> io::Result<Message> {
        let up = &m.upstream;
        let mut msg = Message::query();
        msg.metadata.recursion_desired = true;
        msg.add_query(query.clone());
        let id = msg.metadata.id;
        let bytes = msg.to_vec().map_err(|e| io::Error::other(e.to_string()))?;

        let work = async {
            match up.protocol {
                Protocol::Udp => {
                    let r = UpstreamExchange::udp(up, &bytes, id, query).await?;
                    if r.metadata.truncation {
                        let tcp = TcpStream::connect(up.addr).await?;
                        UpstreamExchange::stream(tcp, &bytes, id, query).await
                    } else {
                        Ok(r)
                    }
                }
                Protocol::Tcp | Protocol::Tls => self.reuse_exchange(m, &bytes, id, query).await,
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
        if let Some(hit) = self.cache.get(query) {
            return Ok(hit);
        }
        let state = self.state();
        let members = state.members(pool)?;
        let healthy: Vec<&Arc<Member>> = members
            .iter()
            .filter(|m| m.healthy.load(Ordering::Relaxed))
            .collect();
        let order = if healthy.is_empty() {
            members.iter().collect()
        } else {
            healthy
        };

        let mut last = "no upstreams configured".to_string();
        for m in order {
            match self.exchange(m, query).await {
                Ok(msg) => {
                    let mut f = Forwarded {
                        rcode: msg.metadata.response_code,
                        answers: msg.answers,
                        authority: msg.authorities,
                    };
                    self.cache.cap(&mut f);
                    self.cache.put(query, &f);
                    return Ok(f);
                }
                Err(e) => last = format!("{}: {e}", m.upstream.addr),
            }
        }
        Err(ForwardError::Failed(last))
    }
}
