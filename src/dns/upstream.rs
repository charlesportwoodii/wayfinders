//! The real `Forwarder`: ordered upstream pools, one shared cache.
//!
//! Each upstream is a plain UDP, TCP or TLS exchange built on the hickory wire format. A pool
//! walks its healthy upstreams in listed order. The health probe (see `health.rs`) flips the
//! `healthy` flag; if no upstream in a pool is healthy, every upstream is tried in order.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::Instant;

use arc_swap::ArcSwap;
use async_trait::async_trait;
use hickory_proto::op::{Message, Query};
use hickory_proto::rr::Name;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;

use super::cache::Cache;
use super::engine::{ForwardError, Forwarded, Forwarder, PoolId};
use super::health;
use crate::config::shared::{Protocol, SharedConfig, Upstream};

/// Time one upstream gets to answer one query.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(2);

/// A byte stream to an upstream (TCP or TLS).
trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// An open stream kept for the next query.
struct Idle {
    io: Box<dyn Io>,
    since: Instant,
}

/// A stream unused for this long is closed instead of reused.
const IDLE_LIFE: Duration = Duration::from_secs(60);

pub(super) struct Member {
    pub(super) upstream: Upstream,
    pub(super) healthy: AtomicBool,
    /// The one reusable stream of a TCP or TLS upstream. A query takes it out while it uses
    /// it, so the lock is never held across I/O and concurrent queries open their own.
    idle: Mutex<Option<Idle>>,
}

#[derive(Default)]
pub(super) struct State {
    forwards: HashMap<Name, Vec<Arc<Member>>>,
    default: Vec<Arc<Member>>,
    /// Every distinct upstream once; the health probe walks this list.
    pub(super) all: Vec<Arc<Member>>,
}

/// Lowercase, absolute: `Lab` and `lab.` give the same key.
fn pool_key(name: &Name) -> Name {
    let mut n = name.to_lowercase();
    n.set_fqdn(true);
    n
}

fn member_for(up: &Upstream, all: &mut Vec<Arc<Member>>, old: &State) -> Arc<Member> {
    if let Some(m) = all.iter().find(|m| m.upstream == *up) {
        return m.clone();
    }
    // Keep the health flag of an upstream that survives a reconfigure.
    let m = old
        .all
        .iter()
        .find(|m| m.upstream == *up)
        .cloned()
        .unwrap_or_else(|| {
            Arc::new(Member {
                upstream: up.clone(),
                healthy: AtomicBool::new(true),
                idle: Mutex::new(None),
            })
        });
    all.push(m.clone());
    m
}

fn build_state(shared: &SharedConfig, old: &State) -> State {
    let mut all = Vec::new();
    let mut forwards = HashMap::new();
    for zone in &shared.forwards {
        let members = zone
            .upstreams
            .iter()
            .map(|u| member_for(u, &mut all, old))
            .collect();
        forwards.entry(pool_key(&zone.name)).or_insert(members);
    }
    let default = shared
        .default_upstreams
        .iter()
        .map(|u| member_for(u, &mut all, old))
        .collect();
    State {
        forwards,
        default,
        all,
    }
}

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
            state: ArcSwap::from_pointee(build_state(shared, &State::default())),
            cache: Cache::new(shared.cache.size, shared.cache.max_ttl),
            roots,
            tls: OnceLock::new(),
        })
    }

    /// Swap in new pools and empty the cache. Queries in flight finish on the old pools.
    pub fn reconfigure(&self, shared: &SharedConfig) {
        let next = build_state(shared, &self.state.load());
        self.state.store(Arc::new(next));
        self.cache.reset(shared.cache.size, shared.cache.max_ttl);
    }

    /// Run the health probe every `interval` until the handle is aborted or the pools drop.
    pub fn spawn_health(self: &Arc<Self>, interval: Duration) -> JoinHandle<()> {
        tokio::spawn(health::run(Arc::downgrade(self), interval))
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

    pub(super) fn state(&self) -> Arc<State> {
        self.state.load_full()
    }

    fn tls_config(&self) -> Arc<ClientConfig> {
        self.tls
            .get_or_init(|| {
                let roots = self.roots.clone().unwrap_or_else(|| RootCertStore {
                    roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
                });
                let cfg = ClientConfig::builder_with_provider(Arc::new(crate::ring_provider()))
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
            .filter(|i| i.since.elapsed() < IDLE_LIFE);
        if let Some(mut idle) = kept {
            match stream_exchange(&mut idle.io, bytes, id, query).await {
                Ok(r) => {
                    idle.since = Instant::now();
                    *m.idle.lock().await = Some(idle);
                    return Ok(r);
                }
                Err(e) => {
                    tracing::debug!(addr = %m.upstream.addr, "kept stream failed, reconnecting: {e}")
                }
            }
        }
        let mut io = self.connect(&m.upstream).await?;
        let r = stream_exchange(&mut io, bytes, id, query).await?;
        *m.idle.lock().await = Some(Idle {
            io,
            since: Instant::now(),
        });
        Ok(r)
    }

    /// One query to one upstream.
    pub(super) async fn exchange(&self, m: &Member, query: &Query) -> io::Result<Message> {
        let up = &m.upstream;
        let mut msg = Message::query();
        msg.metadata.recursion_desired = true;
        msg.add_query(query.clone());
        let id = msg.metadata.id;
        let bytes = msg.to_vec().map_err(|e| io::Error::other(e.to_string()))?;

        let work = async {
            match up.protocol {
                Protocol::Udp => {
                    let r = udp_exchange(up, &bytes, id, query).await?;
                    if r.metadata.truncation {
                        let tcp = TcpStream::connect(up.addr).await?;
                        stream_exchange(tcp, &bytes, id, query).await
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

/// Same ID and the same single question (name compared ignoring case and the final dot).
fn is_reply_to(m: &Message, id: u16, q: &Query) -> bool {
    m.metadata.id == id
        && m.queries.len() == 1
        && m.queries[0].query_type() == q.query_type()
        && m.queries[0].query_class() == q.query_class()
        && {
            let (a, b) = (m.queries[0].name(), q.name());
            a.zone_of(b) && b.zone_of(a)
        }
}

fn parse(buf: &[u8]) -> io::Result<Message> {
    Message::from_vec(buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))
}

async fn udp_exchange(up: &Upstream, bytes: &[u8], id: u16, q: &Query) -> io::Result<Message> {
    let bind = if up.addr.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let sock = UdpSocket::bind(bind).await?;
    sock.connect(up.addr).await?;
    sock.send(bytes).await?;
    let mut buf = vec![0u8; 4096];
    loop {
        let n = sock.recv(&mut buf).await?;
        // Ignore stray or malformed datagrams; the timeout ends the wait.
        if let Ok(m) = parse(&buf[..n])
            && is_reply_to(&m, id, q)
        {
            return Ok(m);
        }
    }
}

/// DNS over a byte stream (TCP or TLS): two-byte length prefix.
async fn stream_exchange<S>(mut s: S, bytes: &[u8], id: u16, q: &Query) -> io::Result<Message>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let len = u16::try_from(bytes.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "query too long"))?;
    s.write_u16(len).await?;
    s.write_all(bytes).await?;
    s.flush().await?;
    loop {
        let len = s.read_u16().await?;
        let mut buf = vec![0u8; len as usize];
        s.read_exact(&mut buf).await?;
        let m = parse(&buf)?;
        if is_reply_to(&m, id, q) {
            return Ok(m);
        }
    }
}

#[async_trait]
impl Forwarder for UpstreamPools {
    async fn forward(&self, pool: &PoolId, query: &Query) -> Result<Forwarded, ForwardError> {
        if let Some(hit) = self.cache.get(query) {
            return Ok(hit);
        }
        let state = self.state();
        let members = match pool {
            PoolId::Default => &state.default,
            PoolId::Forward(name) => state
                .forwards
                .get(&pool_key(name))
                .ok_or_else(|| ForwardError::Failed(format!("no forward pool for {name}")))?,
        };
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
