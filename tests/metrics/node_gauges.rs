use crate::support;

use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use arc_swap::ArcSwap;
use support::fake_consul::FakeConsul;
use support::test_dir::TestDir;
use wayfinder::config::SharedConfig;
use wayfinder::consul::Client;
use wayfinder::dns::{SharedSnapshot, Snapshot, UpstreamPools};
use wayfinder::metrics::{MetricsRegistry, NodeGauges};
use wayfinder::store::{LocalCopy, SyncHandle, SyncOptions, Syncer};
use wayfinder::tls::{CertStore, RingProvider};
use wayfinder::tokens::TokenStore;

const ZONE: &str = "$ORIGIN example.test.\n$TTL 300\n@ IN SOA ns.example.test. admin.example.test. ( 1 3600 600 86400 300 )\nh1 IN A 192.0.2.1\nh2 IN A 192.0.2.2\n";

fn sync(url: url::Url, dir: &TestDir, snap: &SharedSnapshot) -> Arc<SyncHandle> {
    Arc::new(Syncer::spawn_with(
        Client::new(url, None),
        "wf/".into(),
        "node-a".into(),
        LocalCopy::new(dir.0.join("local")),
        snap.clone(),
        Arc::new(|_| {}),
        Arc::new(|_: &[u8], _: &[u8]| {}),
        TokenStore::new_shared(dir.0.join("tokens.json")),
        SyncOptions {
            node_status_every: Duration::from_millis(200),
            max_wait: Duration::from_secs(2),
            backoff_start: Duration::from_millis(50),
            backoff_max: Duration::from_millis(200),
        },
    ))
}

fn snapshot() -> SharedSnapshot {
    Arc::new(ArcSwap::from_pointee(Snapshot {
        overrides: Default::default(),
        zones: Default::default(),
        shared: SharedConfig::parse("").unwrap(),
    }))
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn sync_state_zones_overrides_and_cert_become_gauges() {
    RingProvider::install();
    let fake = FakeConsul::start().await;
    let client = Client::new(fake.url(), None);
    assert!(
        client
            .cas_put("wf/zones/example.test", ZONE.as_bytes(), 0, 0)
            .await
            .unwrap()
    );
    assert!(
        client
            .cas_put(
                "wf/overrides",
                b"192.0.2.9 a.example.test b.example.test\n",
                0,
                0
            )
            .await
            .unwrap()
    );
    let dir = TestDir::new();
    let snap = snapshot();
    let handle = sync(fake.url(), &dir, &snap);
    until("zone synced", || !snap.load().zones.is_empty()).await;
    let certs = CertStore::empty();
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let info = certs
        .install_pem(
            ck.cert.pem().as_bytes(),
            ck.signing_key.serialize_pem().as_bytes(),
        )
        .unwrap();
    let m = MetricsRegistry::new_shared();
    let g = NodeGauges::new_shared(
        m.clone(),
        handle,
        snap.clone(),
        certs,
        UpstreamPools::new(&SharedConfig::parse("").unwrap()),
    );
    g.refresh();
    let s = m.snapshot();
    assert_eq!(s.value("consul_up", &[]), Some(1.0));
    assert!(s.value("sync_applied_index", &[]).unwrap() > 0.0);
    assert!(s.value("sync_last_success_timestamp_seconds", &[]).unwrap() > 1.7e9);
    assert_eq!(
        s.value("zone_records", &[("zone", "example.test")]),
        Some(2.0)
    );
    assert_eq!(s.value("overrides", &[]), Some(2.0));
    assert_eq!(s.value("cache_entries", &[]), Some(0.0));
    let expiry = info
        .not_after
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    assert_eq!(
        s.value("tls_cert_expiry_timestamp_seconds", &[]),
        Some(expiry)
    );
    assert!(s.value("process_start_time_seconds", &[]).unwrap() > 1.7e9);
}

#[tokio::test]
async fn consul_down_and_held_change_show_in_gauges() {
    let mut fake = FakeConsul::start().await;
    let client = Client::new(fake.url(), None);
    let mut big = String::from(ZONE);
    for i in 3..20 {
        big.push_str(&format!("h{i} IN A 192.0.2.{i}\n"));
    }
    assert!(
        client
            .cas_put("wf/zones/example.test", big.as_bytes(), 0, 0)
            .await
            .unwrap()
    );
    let dir = TestDir::new();
    let snap = snapshot();
    let handle = sync(fake.url(), &dir, &snap);
    until("zone synced", || !snap.load().zones.is_empty()).await;
    let (_, index) = {
        let e = client.get("wf/zones/example.test").await.unwrap().unwrap();
        (e.value, e.modify_index)
    };
    assert!(
        client
            .cas_put("wf/zones/example.test", ZONE.as_bytes(), 0, index)
            .await
            .unwrap()
    );
    let m = MetricsRegistry::new_shared();
    let g = NodeGauges::new_shared(
        m.clone(),
        handle,
        snap,
        CertStore::empty(),
        UpstreamPools::new(&SharedConfig::parse("").unwrap()),
    );
    until("bulk change held", || {
        g.refresh();
        m.snapshot().value("sync_held_total", &[("reason", "bulk")]) == Some(1.0)
    })
    .await;
    fake.stop();
    until("consul down seen", || {
        g.refresh();
        m.snapshot().value("consul_up", &[]) == Some(0.0)
    })
    .await;
}
