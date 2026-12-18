use crate::support;

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use arc_swap::ArcSwap;
use hickory_proto::op::ResponseCode;
use support::fake_consul::FakeConsul;
use support::test_dir::TestDir;
use wayfinder::config::SharedConfig;
use wayfinder::consul::Client;
use wayfinder::dns::{SharedSnapshot, Snapshot, UpstreamPools};
use wayfinder::metrics::labels::{ListenerLabel, StepLabel};
use wayfinder::metrics::{ClusterView, MetricsRegistry, NodeGauges};
use wayfinder::store::{LocalCopy, SyncHandle, SyncOptions, Syncer, Writer};
use wayfinder::tls::CertStore;
use wayfinder::tokens::TokenStore;

fn snapshot() -> SharedSnapshot {
    Arc::new(ArcSwap::from_pointee(Snapshot {
        overrides: Default::default(),
        zones: Default::default(),
        shared: SharedConfig::parse("").unwrap(),
    }))
}

fn sync(client: &Client, dir: &TestDir, snap: &SharedSnapshot) -> Arc<SyncHandle> {
    Arc::new(Syncer::spawn_with(
        client.clone(),
        "wf/".into(),
        "node-a".into(),
        LocalCopy::new(dir.0.join("local")),
        snap.clone(),
        Arc::new(|_| {}),
        Arc::new(|_: &[u8], _: &[u8]| {}),
        TokenStore::new_shared(dir.0.join("tokens.json")),
        SyncOptions {
            node_status_every: Duration::from_millis(100),
            max_wait: Duration::from_secs(1),
            backoff_start: Duration::from_millis(50),
            backoff_max: Duration::from_millis(200),
        },
    ))
}

fn view(
    client: &Client,
    handle: Arc<SyncHandle>,
    snap: SharedSnapshot,
) -> (Arc<ClusterView>, Arc<MetricsRegistry>) {
    let m = MetricsRegistry::new_shared();
    let gauges = NodeGauges::new_shared(
        m.clone(),
        handle,
        snap,
        CertStore::empty(),
        UpstreamPools::new(&SharedConfig::parse("").unwrap()),
    );
    let writer = Arc::new(Writer::new(client.clone(), "wf/".into()));
    (ClusterView::new_shared(gauges, writer, "node-a".into()), m)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

async fn put(client: &Client, key: &str, value: serde_json::Value) {
    let full = format!("wf/{key}");
    let index = client
        .get(&full)
        .await
        .unwrap()
        .map_or(0, |e| e.modify_index);
    assert!(
        client
            .cas_put(&full, value.to_string().as_bytes(), 0, index)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn cluster_route_has_every_node_with_node_label_and_last_seen() {
    let mut fake = FakeConsul::start().await;
    let client = Client::new(fake.url(), None);
    let other = MetricsRegistry::new_shared();
    other.query(
        ListenerLabel::Udp,
        StepLabel::Zone,
        ResponseCode::NoError,
        Duration::ZERO,
    );
    let at = now_ms() - 10_000;
    put(
        &client,
        "nodes/node-b",
        serde_json::json!({"at": at, "applied_index": 3, "metrics": other.snapshot()}),
    )
    .await;
    put(
        &client,
        "nodes/node-c",
        serde_json::json!({"at": at, "applied_index": 3, "version": "1.0.0"}),
    )
    .await;
    let dir = TestDir::new();
    let snap = snapshot();
    let (cv, local) = view(&client, sync(&client, &dir, &snap), snap);
    local.query(
        ListenerLabel::Tcp,
        StepLabel::Override,
        ResponseCode::NoError,
        Duration::ZERO,
    );

    let text = cv.render_cluster().await;
    assert!(text.contains("wayfinder_dns_queries_total{node=\"node-a\",listener=\"tcp\",step=\"override\",rcode=\"NOERROR\"} 1"), "{text}");
    assert!(text.contains("wayfinder_dns_queries_total{node=\"node-b\",listener=\"udp\",step=\"zone\",rcode=\"NOERROR\"} 1"));
    assert!(
        !text.contains("node=\"node-c\",listener"),
        "a heartbeat without metrics adds no series"
    );
    let seen_b = format!(
        "wayfinder_node_last_seen_timestamp_seconds{{node=\"node-b\"}} {}",
        at as f64 / 1000.0
    );
    assert!(text.contains(&seen_b), "{text}");
    assert!(text.contains("wayfinder_node_last_seen_timestamp_seconds{node=\"node-c\"}"));
    assert_eq!(
        text.matches("# TYPE wayfinder_dns_queries_total").count(),
        1
    );

    fake.stop();
    tokio::time::sleep(ClusterView::CACHE_FOR + Duration::from_millis(100)).await;
    let text = cv.render_cluster().await;
    assert!(
        text.contains("node=\"node-b\""),
        "the last good read is used while Consul is down"
    );
}

#[tokio::test]
async fn local_route_has_no_node_label() {
    let fake = FakeConsul::start().await;
    let client = Client::new(fake.url(), None);
    let dir = TestDir::new();
    let snap = snapshot();
    let (cv, _) = view(&client, sync(&client, &dir, &snap), snap);
    let text = cv.render_local();
    assert!(text.contains("wayfinder_build_info{version="));
    assert!(!text.contains("node="));
}

#[tokio::test]
async fn heartbeat_carries_metrics_and_last_used() {
    let fake = FakeConsul::start().await;
    let client = Client::new(fake.url(), None);
    let dir = TestDir::new();
    let snap = snapshot();
    let handle = sync(&client, &dir, &snap);
    let (cv, _) = view(&client, handle.clone(), snap);
    let tokens = TokenStore::new_shared(dir.0.join("t2.json"));
    tokens.touch("AAAAAAAA", 1234);
    let beat = cv.clone();
    handle.set_heartbeat(Arc::new(move || {
        let mut extra = serde_json::Map::new();
        extra.insert(
            "metrics".into(),
            serde_json::to_value(beat.local()).unwrap(),
        );
        extra.insert(
            "token_last_used".into(),
            serde_json::to_value(tokens.last_used()).unwrap(),
        );
        extra
    }));
    put(
        &client,
        "overrides",
        serde_json::Value::String(String::new()),
    )
    .await;
    let t = Instant::now();
    loop {
        if let Some(e) = client.get("wf/nodes/node-a").await.unwrap() {
            let v: serde_json::Value = serde_json::from_slice(&e.value).unwrap();
            if v.get("metrics").is_some() {
                assert_eq!(v["token_last_used"]["AAAAAAAA"], 1234);
                assert_eq!(v["metrics"]["version"], 1);
                assert!(v["applied_index"].as_u64().is_some());
                break;
            }
        }
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "no heartbeat with metrics"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(cv.token_last_used().await.get("AAAAAAAA"), Some(&1234));
}
