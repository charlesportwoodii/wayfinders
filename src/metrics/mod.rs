//! Node metrics: atomic counters on the DNS path, a few low-rate series behind a lock, and
//! a snapshot that `/metrics` renders and the heartbeat carries to other nodes.

mod cluster_view;
mod family_samples;
mod heartbeat;
mod histogram;
pub mod labels;
mod metric;
mod node_gauges;
mod node_metrics;
mod process_stats;
mod prometheus_text;
mod sample;
mod upstream_table;
mod zone_table;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use arc_swap::ArcSwap;
use hickory_proto::op::ResponseCode;
use hickory_proto::rr::Name;

pub use cluster_view::ClusterView;
pub use family_samples::FamilySamples;
pub use heartbeat::Heartbeat;
pub use histogram::Histogram;
pub use metric::Metric;
pub use node_gauges::NodeGauges;
pub use node_metrics::NodeMetrics;
pub use process_stats::ProcessStats;
pub use prometheus_text::PrometheusText;
pub use sample::Sample;
pub use upstream_table::UpstreamTable;
pub use zone_table::ZoneTable;

use labels::{CacheResult, DropReason, ListenerLabel, RcodeLabel, StepLabel, UpstreamResult};

/// A low-rate series: family and labels.
type SeriesKey = (Metric, Vec<(String, String)>);

pub struct MetricsRegistry {
    queries: Vec<AtomicU64>,
    durations: Vec<Histogram>,
    dropped: Vec<AtomicU64>,
    truncated: Vec<AtomicU64>,
    stream_conns: Vec<AtomicI64>,
    cache: Vec<AtomicU64>,
    zones: ArcSwap<ZoneTable>,
    upstreams: ArcSwap<UpstreamTable>,
    /// Gauges and low-rate counters set off the DNS path.
    cold: Mutex<BTreeMap<SeriesKey, f64>>,
    /// Held while a label table is rebuilt, so two rebuilds never race.
    relabel: Mutex<()>,
}

impl MetricsRegistry {
    pub fn new_shared() -> Arc<MetricsRegistry> {
        let atomics = |n: usize| (0..n).map(|_| AtomicU64::new(0)).collect::<Vec<_>>();
        let reg = MetricsRegistry {
            queries: atomics(ListenerLabel::COUNT * StepLabel::COUNT * RcodeLabel::COUNT),
            durations: (0..ListenerLabel::COUNT * StepLabel::COUNT)
                .map(|_| Histogram::new(Histogram::QUERY_BOUNDS))
                .collect(),
            dropped: atomics(ListenerLabel::COUNT * DropReason::COUNT),
            truncated: atomics(ListenerLabel::COUNT),
            stream_conns: (0..ListenerLabel::COUNT)
                .map(|_| AtomicI64::new(0))
                .collect(),
            cache: atomics(CacheResult::COUNT),
            zones: ArcSwap::from_pointee(ZoneTable::new(&[], None)),
            upstreams: ArcSwap::from_pointee(UpstreamTable::new(&[], None)),
            cold: Mutex::new(BTreeMap::new()),
            relabel: Mutex::new(()),
        };
        reg.set(
            Metric::BuildInfo,
            &[("version", env!("CARGO_PKG_VERSION"))],
            1.0,
        );
        Arc::new(reg)
    }

    /// One answered query. Index math and atomic adds only.
    pub fn query(
        &self,
        listener: ListenerLabel,
        step: StepLabel,
        rcode: ResponseCode,
        elapsed: Duration,
    ) {
        let r = RcodeLabel::of(rcode);
        let i =
            (listener.index() * StepLabel::COUNT + step.index()) * RcodeLabel::COUNT + r.index();
        self.queries[i].fetch_add(1, Ordering::Relaxed);
        self.durations[listener.index() * StepLabel::COUNT + step.index()].observe(elapsed);
    }

    /// One answer from a local zone. `zone` is the zone that matched.
    pub fn zone_query(&self, zone: &Name, rcode: ResponseCode) {
        self.zones.load().add(zone, RcodeLabel::of(rcode));
    }

    pub fn dropped(&self, listener: ListenerLabel, reason: DropReason) {
        self.dropped[listener.index() * DropReason::COUNT + reason.index()]
            .fetch_add(1, Ordering::Relaxed);
    }

    pub fn truncated(&self, listener: ListenerLabel) {
        self.truncated[listener.index()].fetch_add(1, Ordering::Relaxed);
    }

    /// One stream connection opened (`1`) or closed (`-1`).
    pub fn stream_conns(&self, listener: ListenerLabel, delta: i64) {
        self.stream_conns[listener.index()].fetch_add(delta, Ordering::Relaxed);
    }

    pub fn cache(&self, result: CacheResult) {
        self.cache[result.index()].fetch_add(1, Ordering::Relaxed);
    }

    pub fn upstream(&self, pool: &str, upstream: &str, result: UpstreamResult, elapsed: Duration) {
        self.upstreams
            .load()
            .attempt(pool, upstream, result, elapsed);
    }

    pub fn upstream_healthy(&self, upstream: &str, up: bool) {
        self.upstreams.load().set_healthy(upstream, up);
    }

    /// Sets the zones counted per zone. Counts of zones that stay are kept.
    pub fn relabel_zones(&self, zones: &[Name]) {
        let _one = self.relabel.lock().unwrap_or_else(PoisonError::into_inner);
        let next = ZoneTable::new(zones, Some(&self.zones.load()));
        self.zones.store(Arc::new(next));
    }

    /// Sets the (pool, upstream) pairs counted. Counts of pairs that stay are kept.
    pub fn relabel_upstreams(&self, keys: &[(String, String)]) {
        let _one = self.relabel.lock().unwrap_or_else(PoisonError::into_inner);
        let next = UpstreamTable::new(keys, Some(&self.upstreams.load()));
        self.upstreams.store(Arc::new(next));
    }

    /// Sets a gauge.
    pub fn set(&self, metric: Metric, labels: &[(&str, &str)], value: f64) {
        self.cold
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(Self::key(metric, labels), value);
    }

    /// Adds to a low-rate counter.
    pub fn add(&self, metric: Metric, labels: &[(&str, &str)], n: u64) {
        *self
            .cold
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(Self::key(metric, labels))
            .or_insert(0.0) += n as f64;
    }

    /// Drops every low-rate series of `metric`, so a gauge set per zone or per upstream
    /// loses the ones that are gone.
    pub fn clear(&self, metric: Metric) {
        self.cold
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(m, _), _| *m != metric);
    }

    /// Every series now.
    pub fn snapshot(&self) -> NodeMetrics {
        let mut fams: BTreeMap<Metric, Vec<Sample>> = BTreeMap::new();
        let s = |labels: Vec<(&str, &str)>, value: f64| Sample {
            suffix: String::new(),
            labels: labels
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            value,
        };
        for l in ListenerLabel::ALL {
            for st in StepLabel::ALL {
                for r in RcodeLabel::ALL {
                    let i =
                        (l.index() * StepLabel::COUNT + st.index()) * RcodeLabel::COUNT + r.index();
                    let v = self.queries[i].load(Ordering::Relaxed) as f64;
                    fams.entry(Metric::DnsQueriesTotal).or_default().push(s(
                        vec![
                            (ListenerLabel::LABEL, l.as_str()),
                            (StepLabel::LABEL, st.as_str()),
                            (RcodeLabel::LABEL, r.as_str()),
                        ],
                        v,
                    ));
                }
                let h = &self.durations[l.index() * StepLabel::COUNT + st.index()];
                Self::hist(
                    fams.entry(Metric::DnsQueryDurationSeconds).or_default(),
                    &[
                        (ListenerLabel::LABEL, l.as_str()),
                        (StepLabel::LABEL, st.as_str()),
                    ],
                    h,
                );
            }
            for d in DropReason::ALL {
                let v = self.dropped[l.index() * DropReason::COUNT + d.index()]
                    .load(Ordering::Relaxed) as f64;
                fams.entry(Metric::DnsDroppedTotal).or_default().push(s(
                    vec![
                        (ListenerLabel::LABEL, l.as_str()),
                        (DropReason::LABEL, d.as_str()),
                    ],
                    v,
                ));
            }
            fams.entry(Metric::DnsTruncatedTotal).or_default().push(s(
                vec![(ListenerLabel::LABEL, l.as_str())],
                self.truncated[l.index()].load(Ordering::Relaxed) as f64,
            ));
            fams.entry(Metric::DnsStreamConnections)
                .or_default()
                .push(s(
                    vec![(ListenerLabel::LABEL, l.as_str())],
                    self.stream_conns[l.index()].load(Ordering::Relaxed).max(0) as f64,
                ));
        }
        for c in CacheResult::ALL {
            fams.entry(Metric::CacheLookupsTotal).or_default().push(s(
                vec![(CacheResult::LABEL, c.as_str())],
                self.cache[c.index()].load(Ordering::Relaxed) as f64,
            ));
        }
        for (zone, r, v) in self.zones.load().read() {
            fams.entry(Metric::DnsZoneQueriesTotal).or_default().push(s(
                vec![("zone", zone.as_str()), (RcodeLabel::LABEL, r.as_str())],
                v as f64,
            ));
        }
        let ups = self.upstreams.load();
        for (i, (pool, up)) in ups.keys().iter().enumerate() {
            let base = [("pool", pool.as_str()), ("upstream", up.as_str())];
            for r in UpstreamResult::ALL {
                let mut labels = base.to_vec();
                labels.push((UpstreamResult::LABEL, r.as_str()));
                fams.entry(Metric::UpstreamAttemptsTotal)
                    .or_default()
                    .push(s(labels, ups.count(i, r) as f64));
            }
            Self::hist(
                fams.entry(Metric::UpstreamDurationSeconds).or_default(),
                &base,
                ups.duration(i),
            );
            fams.entry(Metric::UpstreamHealthy)
                .or_default()
                .push(s(base.to_vec(), if ups.healthy(i) { 1.0 } else { 0.0 }));
        }
        for ((m, labels), v) in self
            .cold
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            fams.entry(*m).or_default().push(Sample {
                suffix: String::new(),
                labels: labels.clone(),
                value: *v,
            });
        }
        NodeMetrics {
            version: NodeMetrics::VERSION,
            families: fams
                .into_iter()
                .map(|(m, samples)| FamilySamples {
                    name: m.short().to_string(),
                    samples,
                })
                .collect(),
        }
    }

    fn hist(out: &mut Vec<Sample>, labels: &[(&str, &str)], h: &Histogram) {
        let base: Vec<(String, String)> = labels
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let (buckets, sum, count) = h.read();
        for (le, n) in buckets {
            let mut l = base.clone();
            l.push(("le".into(), le));
            out.push(Sample {
                suffix: "_bucket".into(),
                labels: l,
                value: n as f64,
            });
        }
        out.push(Sample {
            suffix: "_sum".into(),
            labels: base.clone(),
            value: sum,
        });
        out.push(Sample {
            suffix: "_count".into(),
            labels: base,
            value: count as f64,
        });
    }

    fn key(metric: Metric, labels: &[(&str, &str)]) -> SeriesKey {
        (
            metric,
            labels
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
    }
}
