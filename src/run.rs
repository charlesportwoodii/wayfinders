//! `wayfinder run`: wires every part together and keeps DNS up whatever else fails.
//!
//! Start order: load the local copy into the snapshot (DNS can answer at once), start the DNS
//! listeners, bind the HTTPS ports, then start the syncer, the upstream health probe and the
//! certificate watcher, and last serve HTTPS. A Consul outage never stops a listener.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinHandle;
use tracing_subscriber::EnvFilter;

use crate::config::SharedConfig;
use crate::config::node::{ListenerKind, LogConfig, NodeConfig};
use crate::consul::Client;
use crate::dns::server::{self, DnsServer, EndGuard, ServerError};
use crate::dns::snapshot::{SharedSnapshot, Snapshot};
use crate::dns::{Engine, UpstreamPools};
use crate::http;
use crate::http::server::HttpServer;
use crate::http::ui::auth::{Auth, AuthError};
use crate::http::ui::{AppState, router};
use crate::overrides::Overrides;
use crate::store::write::Writer;
use crate::store::{LocalCopy, SyncHandle, Syncer};
use crate::tls::{CertStore, TlsError};

/// How often the upstreams are probed.
const HEALTH_EVERY: Duration = Duration::from_secs(5);
/// Tombstones are pruned once a day, the first time a minute after startup.
const PRUNE_FIRST: Duration = Duration::from_secs(60);
const PRUNE_EVERY: Duration = Duration::from_secs(86_400);
/// How often the certificate files are checked for a new pair.
const CERT_CHECK_EVERY: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("cannot start the web login: {0}")]
    Auth(#[from] AuthError),
    #[error("cannot load the TLS certificate: {0}")]
    Tls(#[from] TlsError),
    #[error("cannot start a listener: {0}")]
    Listener(#[from] ServerError),
    #[error("cannot start the signal handler: {0}")]
    Signal(std::io::Error),
    #[error("a part of the node stopped: {0}")]
    Fatal(String),
}

/// Background tasks and the syncer; dropping the guard stops them all. The syncer belongs
/// here, not to the web app, so it runs for as long as the node does.
struct Tasks {
    tasks: Vec<JoinHandle<()>>,
    https: Vec<JoinHandle<()>>,
    sync: Option<Arc<SyncHandle>>,
}

impl Drop for Tasks {
    fn drop(&mut self) {
        for t in self.tasks.iter().chain(&self.https) {
            t.abort();
        }
        if let Some(sync) = &self.sync {
            sync.stop();
        }
    }
}

/// A started node. Dropping it stops everything.
pub struct Running {
    dns: DnsServer,
    addrs: Vec<(ListenerKind, SocketAddr)>,
    fatal: UnboundedReceiver<String>,
    _tasks: Tasks,
}

impl Running {
    /// Resolves with a message when a DNS listener or the HTTPS server ends without a stop
    /// request. The caller must then stop and exit non-zero so the service manager restarts it.
    pub async fn fatal(&mut self) -> String {
        match self.fatal.recv().await {
            Some(m) => m,
            None => std::future::pending().await,
        }
    }

    /// Stop one DNS listener task, as if its transport died. For tests.
    #[doc(hidden)]
    pub fn kill_dns_listener(&self, index: usize) {
        self.dns.kill_listener(index);
    }

    /// Every listener with its bound address: DNS listeners first, then HTTPS.
    pub fn local_addrs(&self) -> Vec<(ListenerKind, SocketAddr)> {
        self.addrs.clone()
    }

    /// Stop the HTTPS servers only. DNS and the syncer keep running. For tests of that promise.
    #[doc(hidden)]
    pub fn stop_https(&self) {
        for t in &self._tasks.https {
            t.abort();
        }
    }

    /// Stop accepting and wait for the DNS listeners to finish.
    pub async fn shutdown(self) {
        let Running { dns, _tasks, .. } = self;
        drop(_tasks);
        dns.shutdown().await;
    }
}

fn empty_snapshot() -> Snapshot {
    Snapshot {
        overrides: Overrides::default(),
        zones: Default::default(),
        shared: SharedConfig::parse("").expect("an empty shared config parses"),
    }
}

/// Start every part of the node. Returns when the listeners are bound.
pub async fn start(cfg: NodeConfig) -> Result<Running, RunError> {
    crate::install_crypto_provider();
    // A bad password hash is a config mistake: stop before anything is bound.
    let auth = Arc::new(Auth::new(&cfg.auth)?);
    let certs = CertStore::load(&cfg.tls)?;

    // DNS answers from the local copy before Consul is asked anything.
    let local = LocalCopy::new(cfg.data_dir.clone());
    let first = match local.load() {
        Ok(Some(s)) => s,
        Ok(None) => empty_snapshot(),
        Err(e) => {
            tracing::warn!("local copy not loaded, starting empty: {e}");
            empty_snapshot()
        }
    };
    let pools = UpstreamPools::new(&first.shared);
    let snapshot: SharedSnapshot = Arc::new(ArcSwap::from_pointee(first));
    let engine = Arc::new(Engine::new(snapshot.clone(), pools.clone()));

    let mut dns = server::spawn_with_query_log(
        engine.clone(),
        &cfg.listeners,
        certs.clone(),
        cfg.log.query_log,
    )
    .await?;
    let fatal_tx = dns.fatal_sender();
    let fatal = dns.take_fatal().expect("the fatal channel is taken once");
    let mut addrs = dns.local_addrs();
    let mut tasks = Tasks {
        tasks: Vec::new(),
        https: Vec::new(),
        sync: None,
    };

    // Bind the HTTPS ports first, so the Status page can list the real addresses.
    let mut https = Vec::new();
    for l in cfg
        .listeners
        .iter()
        .filter(|l| l.kind == ListenerKind::Https)
    {
        let tcp = http::server::bind(l.addr).await?;
        let bound = tcp.local_addr().map_err(|source| ServerError::Bind {
            kind: ListenerKind::Https,
            addr: l.addr,
            source,
        })?;
        addrs.push((ListenerKind::Https, bound));
        https.push(tcp);
    }

    // The syncer reloads the local copy itself, then follows Consul. A change in the shared
    // config rebuilds the upstream pools.
    let client = Client::new(cfg.consul.address.clone(), cfg.consul.token.clone());
    let on_change_pools = pools.clone();
    let sync = Arc::new(Syncer::spawn(
        client.clone(),
        cfg.consul.prefix.clone(),
        cfg.node_name.clone(),
        local,
        snapshot.clone(),
        Arc::new(move |s: &Snapshot| on_change_pools.reconfigure(&s.shared)),
    ));
    let writer = Writer::new(client, cfg.consul.prefix.clone());
    tasks.tasks.push(tokio::spawn(prune_loop(
        writer.clone(),
        PRUNE_FIRST,
        PRUNE_EVERY,
    )));
    tasks.sync = Some(sync.clone());
    tasks.tasks.push(pools.spawn_health(HEALTH_EVERY));
    tasks.tasks.push(certs.spawn_watch(CERT_CHECK_EVERY));

    if !https.is_empty() {
        let state = AppState {
            writer: Arc::new(writer),
            snapshot,
            sync,
            pools,
            auth,
            node_name: cfg.node_name.clone(),
            listeners: addrs.clone(),
        };
        let app = http::app(engine).merge(router(state));
        for tcp in https {
            let server = http::server::spawn_bound(tcp, app.clone(), certs.clone())?;
            // The guard is made here, so it fires even when the task is stopped before its first poll.
            let guard = EndGuard {
                tx: fatal_tx.clone(),
                cancel: None,
                what: format!("HTTPS server on {} stopped", server.local_addr()),
            };
            tasks.https.push(tokio::spawn(watch_http(server, guard)));
        }
    }

    for (kind, addr) in &addrs {
        tracing::info!(?kind, %addr, "listening");
    }
    Ok(Running {
        dns,
        addrs,
        fatal,
        _tasks: tasks,
    })
}

/// Remove tombstones older than 30 days: first after `first`, then every `every`. Every node
/// runs this; the first to finish does the work and the rest find nothing. A failure is
/// logged and the next round tries again.
#[doc(hidden)]
pub async fn prune_loop(writer: Writer, first: Duration, every: Duration) {
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + first, every);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        if let Err(e) = writer.prune_tombstones(std::time::SystemTime::now()).await {
            tracing::warn!("tombstone pruning failed: {e}");
        }
    }
}

/// Logs at error level if the HTTPS accept task ends. Dropping this task stops the server.
async fn watch_http(mut server: HttpServer, _guard: EndGuard) {
    let result = server.ended().await;
    tracing::error!(addr = %server.local_addr(), ?result, "HTTPS server stopped unexpectedly");
}

/// Send logs to stdout (journald picks them up). `level` takes the usual filter syntax, for
/// example `info` or `info,wayfinder=debug`. Does nothing when a logger is already set.
pub fn init_logging(log: &LogConfig) {
    let (filter, bad) = match EnvFilter::try_new(&log.level) {
        Ok(f) => (f, false),
        Err(_) => (EnvFilter::new("info"), true),
    };
    // journald stamps every line, so the logger adds no time.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .without_time()
        .with_writer(std::io::stdout)
        .try_init();
    if bad {
        tracing::warn!(level = %log.level, "log level is not valid, using `info`");
    }
}

/// `wayfinder run`: start, then wait for Ctrl-C or SIGTERM and shut down.
pub async fn serve(cfg: NodeConfig) -> Result<(), RunError> {
    init_logging(&cfg.log);
    let mut running = start(cfg).await?;
    let result = tokio::select! {
        r = wait_for_stop() => r.map_err(RunError::Signal),
        msg = running.fatal() => {
            tracing::error!("{msg}; stopping so the service manager restarts the node");
            Err(RunError::Fatal(msg))
        }
    };
    tracing::info!("stopping");
    running.shutdown().await;
    result
}

#[cfg(unix)]
async fn wait_for_stop() -> std::io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    tokio::select! {
        r = tokio::signal::ctrl_c() => r,
        _ = term.recv() => Ok(()),
    }
}

#[cfg(not(unix))]
async fn wait_for_stop() -> std::io::Result<()> {
    tokio::signal::ctrl_c().await
}
