use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Metric, MetricsRegistry, ProcessStats};
use crate::dns::{SharedSnapshot, UpstreamPools};
use crate::store::SyncHandle;
use crate::tls::CertStore;

/// Copies node state that changes slowly into the registry's gauges. Called before each
/// render and each heartbeat, never on the DNS path.
pub struct NodeGauges {
    metrics: Arc<MetricsRegistry>,
    sync: Arc<SyncHandle>,
    snapshot: SharedSnapshot,
    certs: Arc<CertStore>,
    pools: Arc<UpstreamPools>,
    started: SystemTime,
}

impl NodeGauges {
    pub fn new_shared(
        metrics: Arc<MetricsRegistry>,
        sync: Arc<SyncHandle>,
        snapshot: SharedSnapshot,
        certs: Arc<CertStore>,
        pools: Arc<UpstreamPools>,
    ) -> Arc<NodeGauges> {
        Arc::new(NodeGauges {
            metrics,
            sync,
            snapshot,
            certs,
            pools,
            started: SystemTime::now(),
        })
    }

    pub fn metrics(&self) -> &Arc<MetricsRegistry> {
        &self.metrics
    }

    pub fn refresh(&self) {
        let m = &self.metrics;
        let st = self.sync.status();
        m.set(Metric::ConsulUp, &[], if st.consul_ok { 1.0 } else { 0.0 });
        m.set(Metric::SyncAppliedIndex, &[], st.index as f64);
        if let Some(t) = st.last_sync {
            m.set(Metric::SyncLastSuccessTimestampSeconds, &[], Self::unix(t));
        }
        for (reason, n) in &st.held {
            m.set(Metric::SyncHeldTotal, &[("reason", reason)], *n as f64);
        }

        let snap = self.snapshot.load();
        m.clear(Metric::ZoneRecords);
        for (name, z) in &snap.zones {
            let label = name.to_ascii();
            m.set(
                Metric::ZoneRecords,
                &[("zone", label.trim_end_matches('.'))],
                z.record_count() as f64,
            );
        }
        let names: usize = snap.overrides.entries.iter().map(|e| e.names.len()).sum();
        m.set(Metric::Overrides, &[], names as f64);
        m.set(Metric::CacheEntries, &[], self.pools.cache_entries() as f64);

        match self.certs.info() {
            Some(info) => m.set(
                Metric::TlsCertExpiryTimestampSeconds,
                &[],
                Self::unix(info.not_after),
            ),
            None => m.clear(Metric::TlsCertExpiryTimestampSeconds),
        }
        m.set(
            Metric::ProcessStartTimeSeconds,
            &[],
            Self::unix(self.started),
        );
        if let Some(p) = ProcessStats::read() {
            m.set(Metric::ProcessResidentMemoryBytes, &[], p.rss_bytes as f64);
            m.set(Metric::ProcessCpuSecondsTotal, &[], p.cpu_seconds);
        }
    }

    fn unix(t: SystemTime) -> f64 {
        t.duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    }
}
