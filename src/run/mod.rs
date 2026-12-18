//! `wayfinder run`: wires every part together and keeps DNS up whatever else fails.
//!
//! Start order: load the local copy into the snapshot (DNS can answer at once), start the DNS
//! listeners, bind the HTTPS ports, then start the syncer and the upstream health probe, and
//! last serve HTTPS. A Consul outage never stops a listener.

mod running;
mod runtime_urls;
mod stop_signal;
mod tasks;
mod tombstone_pruner;

use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;

use crate::acme::{AcmeHttp, AcmeIssuer, AcmeService, AcmeStatus, CloudflareDns, Propagation};
use crate::config::SharedConfig;
use crate::config::{ListenerKind, NodeConfig};
use crate::consul::Client;
use crate::dns::DnsServer;
use crate::dns::EndGuard;
use crate::dns::{Engine, UpstreamPools};
use crate::dns::{SharedSnapshot, Snapshot};
use crate::errors::{RunError, ServerError};
use crate::http::api::{ApiApp, ApiState, FailLimiter};
use crate::http::metrics::MetricsApp;
use crate::http::ui::{AppState, Auth, UiApp};
use crate::http::{HttpApp, HttpServer};
use crate::logging::LogSetup;
use crate::metrics::{ClusterView, MetricsRegistry, NodeGauges};
use crate::overrides::Overrides;
use crate::store::Writer;
use crate::store::{LocalCopy, OnTls, Syncer, TlsCopy};
use crate::tls::CertStore;
use crate::tokens::{TokenStore, TokenWriter};
pub use running::Running;
pub use runtime_urls::RuntimeUrls;
use stop_signal::StopSignal;
use tasks::Tasks;
pub use tombstone_pruner::TombstonePruner;

/// How often the upstreams are probed.
const HEALTH_EVERY: Duration = Duration::from_secs(5);
/// Tombstones are pruned once a day, the first time a minute after startup.
const PRUNE_FIRST: Duration = Duration::from_secs(60);
const PRUNE_EVERY: Duration = Duration::from_secs(86_400);

pub struct NodeRuntime;

impl NodeRuntime {
    fn empty_snapshot() -> Snapshot {
        Snapshot {
            overrides: Overrides::default(),
            zones: Default::default(),
            shared: SharedConfig::parse("").expect("an empty shared config parses"),
        }
    }

    /// Serve a pair from Consul and keep it on disk. A bad pair changes nothing.
    fn on_tls(certs: Arc<CertStore>, copy: TlsCopy) -> OnTls {
        Arc::new(
            move |cert: &[u8], key: &[u8]| match certs.install_pem(cert, key) {
                Ok(info) => {
                    curia::info!("certificate from consul loaded", { "names": info.names.join(", ") });
                    if let Err(e) = copy.save(cert, key) {
                        curia::warn!("local TLS copy not saved", { "error": e.to_string() });
                    }
                }
                Err(e) => {
                    curia::warn!("certificate from consul not loaded", { "error": e.to_string() });
                }
            },
        )
    }

    /// Start every part of the node. Returns when the listeners are bound.
    pub async fn start(cfg: NodeConfig) -> Result<Running, RunError> {
        Self::start_with(cfg, RuntimeUrls::default()).await
    }

    /// The ACME service, when the node has an `acme` block.
    fn acme_service(
        cfg: &NodeConfig,
        client: &Client,
        urls: &RuntimeUrls,
    ) -> Option<(AcmeService, Arc<AcmeStatus>)> {
        let acme = cfg.acme.as_ref()?;
        let http = reqwest::Client::new();
        let issuer = AcmeIssuer::new(
            client.clone(),
            cfg.consul.prefix.clone(),
            acme.email.clone(),
            acme.directory.clone(),
            CloudflareDns::new(
                http.clone(),
                urls.cloudflare_api.clone(),
                acme.cloudflare.api_token.clone(),
            ),
            Propagation::new(
                http,
                urls.doh.clone(),
                urls.timing.propagation_timeout,
                urls.timing.propagation_every,
            ),
            AcmeHttp::new(urls.acme_roots.clone()),
        );
        let status = AcmeStatus::new_shared();
        let service = AcmeService::new(
            client.clone(),
            cfg.consul.prefix.clone(),
            cfg.node_name.clone(),
            acme.domains.clone(),
            Arc::new(issuer),
            urls.timing.clone(),
            status.clone(),
        );
        Some((service, status))
    }

    /// `start` with the ACME endpoints and timings given.
    pub async fn start_with(cfg: NodeConfig, urls: RuntimeUrls) -> Result<Running, RunError> {
        crate::tls::RingProvider::install();
        // A bad password hash is a config mistake: stop before anything is bound.
        let auth = Arc::new(Auth::new(&cfg.auth)?);
        // TLS serves the last good pair from disk until Consul sends one.
        let certs = CertStore::empty();
        let tls_copy = TlsCopy::new(&cfg.data_dir);
        match tls_copy.load() {
            Ok(Some((cert, key))) => {
                if let Err(e) = certs.install_pem(&cert, &key) {
                    curia::warn!("local TLS copy not loaded", { "error": e.to_string() });
                }
            }
            Ok(None) => {
                curia::info!("no local TLS copy; TLS handshakes fail until a certificate arrives")
            }
            Err(e) => curia::warn!("local TLS copy not read", { "error": e.to_string() }),
        }

        // DNS answers from the local copy before Consul is asked anything.
        let local = LocalCopy::new(cfg.data_dir.clone());
        let first = match local.load() {
            Ok(Some(s)) => s,
            Ok(None) => Self::empty_snapshot(),
            Err(e) => {
                curia::warn!("local copy not loaded, starting empty", { "error": e.to_string() });
                Self::empty_snapshot()
            }
        };
        let metrics = MetricsRegistry::new_shared();
        metrics.relabel_zones(&first.zones.keys().cloned().collect::<Vec<_>>());
        let pools = UpstreamPools::new(&first.shared);
        pools.attach_metrics(metrics.clone());
        let snapshot: SharedSnapshot = Arc::new(ArcSwap::from_pointee(first));
        let engine = Arc::new(Engine::new(snapshot.clone(), pools.clone()));

        let mut dns = DnsServer::spawn_with_query_log(
            engine.clone(),
            &cfg.listeners,
            certs.clone(),
            cfg.log.query_log,
            metrics.clone(),
        )
        .await?;
        let fatal_tx = dns.fatal_sender();
        let fatal = dns.take_fatal().expect("the fatal channel is taken once");
        let mut addrs = dns.local_addrs();
        let mut tasks = Tasks::new();

        // Bind the HTTPS ports first, so the Status page can list the real addresses.
        let mut https = Vec::new();
        for l in cfg
            .listeners
            .iter()
            .filter(|l| l.kind == ListenerKind::Https)
        {
            let tcp = HttpServer::bind(l.addr).await?;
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
        let on_change_metrics = metrics.clone();
        let tokens = TokenStore::new_shared(cfg.data_dir.join("tokens.json"));
        // Tokens are checked from the local file before the first sync, as DNS is.
        if let Err(e) = tokens.load_local() {
            curia::warn!("local token file not loaded", { "error": e.to_string() });
        }
        let sync = Arc::new(Syncer::spawn(
            client.clone(),
            cfg.consul.prefix.clone(),
            cfg.node_name.clone(),
            local,
            snapshot.clone(),
            Arc::new(move |s: &Snapshot| {
                on_change_pools.reconfigure(&s.shared);
                on_change_metrics.relabel_zones(&s.zones.keys().cloned().collect::<Vec<_>>());
            }),
            Self::on_tls(certs.clone(), tls_copy),
            tokens.clone(),
        ));
        let writer = Arc::new(Writer::new(client.clone(), cfg.consul.prefix.clone()));
        let gauges = NodeGauges::new_shared(
            metrics.clone(),
            sync.clone(),
            snapshot.clone(),
            certs.clone(),
            pools.clone(),
        );
        let cluster = ClusterView::new_shared(gauges, writer.clone(), cfg.node_name.clone());
        let (beat_cluster, beat_tokens) = (cluster.clone(), tokens.clone());
        sync.set_heartbeat(Arc::new(move || {
            let mut extra = serde_json::Map::new();
            if let Ok(m) = serde_json::to_value(beat_cluster.local()) {
                extra.insert("metrics".into(), m);
            }
            if let Ok(t) = serde_json::to_value(beat_tokens.last_used()) {
                extra.insert("token_last_used".into(), t);
            }
            extra
        }));
        tasks.tasks.push(tokio::spawn(TombstonePruner::run(
            (*writer).clone(),
            PRUNE_FIRST,
            PRUNE_EVERY,
        )));
        tasks.sync = Some(sync.clone());
        tasks.tasks.push(pools.spawn_health(HEALTH_EVERY));
        let acme = match Self::acme_service(&cfg, &client, &urls) {
            Some((service, status)) => {
                tasks.tasks.push(service.spawn());
                Some(status)
            }
            None => None,
        };

        if !https.is_empty() {
            let api = ApiState::new_shared(
                writer.clone(),
                snapshot.clone(),
                sync.clone(),
                tokens.clone(),
                FailLimiter::new(),
                metrics.clone(),
            );
            let state = AppState {
                writer,
                snapshot,
                sync,
                pools,
                auth,
                tokens,
                token_writer: Arc::new(TokenWriter::new(client.clone(), cfg.consul.prefix.clone())),
                node_name: cfg.node_name.clone(),
                listeners: addrs.clone(),
                certs: certs.clone(),
                acme,
                cluster: cluster.clone(),
            };
            let app = HttpApp::router(engine, metrics.clone())
                .merge(UiApp::router(state))
                .merge(ApiApp::router(api))
                .merge(MetricsApp::router(cluster));
            for tcp in https {
                let server = HttpServer::spawn_bound(tcp, app.clone(), certs.clone())?;
                // The guard is made here, so it fires even when the task is stopped before its first poll.
                let guard = EndGuard::new(
                    fatal_tx.clone(),
                    None,
                    format!("HTTPS server on {} stopped", server.local_addr()),
                );
                tasks
                    .https
                    .push(tokio::spawn(Tasks::watch_http(server, guard)));
            }
        }

        for (kind, addr) in &addrs {
            curia::info!("listening", {
                "kind": format!("{kind:?}"),
                "addr": addr.to_string()
            });
        }
        Ok(Running::new(dns, addrs, fatal, tasks))
    }

    /// `wayfinder run`: start, then wait for Ctrl-C or SIGTERM and shut down.
    pub async fn serve(cfg: NodeConfig) -> Result<(), RunError> {
        LogSetup::install(&cfg.log);
        let mut running = Self::start(cfg).await?;
        let result = tokio::select! {
            r = StopSignal::wait() => r.map_err(RunError::Signal),
            msg = running.fatal() => {
                curia::error!("stopping so the service manager restarts the node", { "reason": msg.clone() });
                Err(RunError::Fatal(msg))
            }
        };
        curia::info!("stopping");
        running.shutdown().await;
        result
    }
}
