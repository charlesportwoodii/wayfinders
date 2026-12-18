use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::time::Instant;

use super::{FamilySamples, Heartbeat, Metric, NodeGauges, NodeMetrics, PrometheusText, Sample};
use crate::store::Writer;

/// Every node's heartbeat by node name, and when `nodes/` was read.
type NodesRead = Option<(Instant, Vec<(String, Heartbeat)>)>;

/// Metrics of this node and of every node that writes a heartbeat to Consul.
pub struct ClusterView {
    gauges: Arc<NodeGauges>,
    writer: Arc<Writer>,
    node: String,
    /// The last good read of `nodes/` and when it was made.
    cache: Mutex<NodesRead>,
}

impl ClusterView {
    /// A read of `nodes/` younger than this is reused.
    pub const CACHE_FOR: Duration = Duration::from_secs(5);

    pub fn new_shared(
        gauges: Arc<NodeGauges>,
        writer: Arc<Writer>,
        node: String,
    ) -> Arc<ClusterView> {
        Arc::new(ClusterView {
            gauges,
            writer,
            node,
            cache: Mutex::new(None),
        })
    }

    /// This node's metrics now.
    pub fn local(&self) -> NodeMetrics {
        self.gauges.refresh();
        self.gauges.metrics().snapshot()
    }

    /// `/metrics`: this node only.
    pub fn render_local(&self) -> String {
        PrometheusText::render(&[(None, &self.local())])
    }

    /// `/metrics/cluster`: this node live and the others from their last heartbeat, each with
    /// a `node` label, plus how old each node's data is. While Consul is down the last read
    /// of the others is used.
    pub async fn render_cluster(&self) -> String {
        let local = self.local();
        let others = self.others().await;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let mut seen = vec![Self::seen(&self.node, now)];
        let mut nodes: Vec<(String, NodeMetrics)> = Vec::new();
        for (name, hb) in others {
            if name == self.node {
                continue;
            }
            seen.push(Self::seen(&name, hb.at as f64 / 1000.0));
            if let Some(m) = hb.metrics {
                nodes.push((name, m));
            }
        }
        let seen = NodeMetrics {
            version: NodeMetrics::VERSION,
            families: vec![FamilySamples {
                name: Metric::NodeLastSeenTimestampSeconds.short().into(),
                samples: seen,
            }],
        };
        let mut all: Vec<(Option<&str>, &NodeMetrics)> = vec![(Some(self.node.as_str()), &local)];
        all.extend(nodes.iter().map(|(n, m)| (Some(n.as_str()), m)));
        all.push((None, &seen));
        PrometheusText::render(&all)
    }

    /// The newest use of each token across every node's heartbeat.
    pub async fn token_last_used(&self) -> HashMap<String, u64> {
        let mut out: HashMap<String, u64> = HashMap::new();
        for (_, hb) in self.others().await {
            for (id, at) in hb.token_last_used {
                let slot = out.entry(id).or_insert(0);
                *slot = (*slot).max(at);
            }
        }
        out
    }

    /// Every node's heartbeat, read at most once per `CACHE_FOR`.
    async fn others(&self) -> Vec<(String, Heartbeat)> {
        {
            let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((at, list)) = cache.as_ref()
                && at.elapsed() < Self::CACHE_FOR
            {
                return list.clone();
            }
        }
        match self.writer.list("nodes/").await {
            Ok(all) => {
                let list: Vec<(String, Heartbeat)> = all
                    .into_iter()
                    .filter_map(|(key, value)| {
                        let name = key.strip_prefix("nodes/")?.to_string();
                        let hb = serde_json::from_slice(&value).ok()?;
                        Some((name, hb))
                    })
                    .collect();
                *self.cache.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some((Instant::now(), list.clone()));
                list
            }
            Err(_) => {
                // The failed read is stamped too, so Consul is asked at most once per
                // `CACHE_FOR` while it is down; the last good list stays.
                let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
                let list = cache.as_ref().map(|(_, l)| l.clone()).unwrap_or_default();
                *cache = Some((Instant::now(), list.clone()));
                list
            }
        }
    }

    fn seen(node: &str, unix: f64) -> Sample {
        Sample {
            suffix: String::new(),
            labels: vec![("node".into(), node.into())],
            value: unix,
        }
    }
}
