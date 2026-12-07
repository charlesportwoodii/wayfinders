mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use support::fake_consul::FakeConsul;
use wayfinder::config::SharedConfig;
use wayfinder::consul::Client;
use wayfinder::dns::snapshot::{SharedSnapshot, Snapshot};
use wayfinder::overrides::Overrides;
use wayfinder::store::{LocalCopy, SyncHandle, SyncOptions, Syncer};
use wayfinder::zone;

const PREFIX: &str = "wf/";
const SHARED: &str = "default {\n  upstream {\n    address = \"198.51.100.1:53\"\n  }\n}\n";

fn zone_text(records: usize) -> String {
    let mut t = String::from(
        "$ORIGIN example.test.\n$TTL 300\n@ IN SOA ns.example.test. admin.example.test. ( 1 3600 600 86400 300 )\n",
    );
    for i in 0..records {
        t.push_str(&format!("h{i} IN A 192.0.2.{}\n", i + 1));
    }
    t
}

fn empty_snapshot() -> SharedSnapshot {
    Arc::new(ArcSwap::from_pointee(Snapshot {
        overrides: Overrides::default(),
        zones: Default::default(),
        shared: SharedConfig::parse("").unwrap(),
    }))
}

fn fast() -> SyncOptions {
    SyncOptions {
        node_status_every: Duration::from_millis(200),
        max_wait: Duration::from_secs(5),
        backoff_start: Duration::from_millis(50),
        backoff_max: Duration::from_millis(200),
    }
}

fn start(
    url: url::Url,
    dir: &std::path::Path,
    snap: &SharedSnapshot,
    changes: Arc<AtomicUsize>,
) -> SyncHandle {
    Syncer::spawn_with(
        Client::new(url, None),
        PREFIX.into(),
        "node-a".into(),
        LocalCopy::new(dir.to_path_buf()),
        snap.clone(),
        Arc::new(move |_| {
            changes.fetch_add(1, Ordering::SeqCst);
        }),
        fast(),
    )
}

async fn until(what: &str, limit: Duration, mut f: impl FnMut() -> bool) -> Duration {
    let t = Instant::now();
    while t.elapsed() < limit {
        if f() {
            return t.elapsed();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}

fn zone_records(snap: &SharedSnapshot) -> Option<usize> {
    snap.load().zones.values().next().map(|z| z.record_count())
}

async fn seed(c: &Client, records: usize) {
    assert!(
        c.cas_put("wf/zones/example.test", zone_text(records).as_bytes(), 0, 0)
            .await
            .unwrap()
    );
    assert!(
        c.cas_put("wf/overrides", b"192.0.2.9 box.example.test\n", 0, 0)
            .await
            .unwrap()
    );
    assert!(
        c.cas_put("wf/shared.hcl", SHARED.as_bytes(), 0, 0)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn startup_serves_local_copy_while_consul_down() {
    let dir = tempdir("startup");
    let z = zone::parse("example.test.", &zone_text(4)).unwrap();
    let saved = Snapshot {
        overrides: Overrides::parse("192.0.2.9 box.example.test\n").unwrap(),
        zones: [(z.origin.clone(), z)].into_iter().collect(),
        shared: SharedConfig::parse(SHARED).unwrap(),
    };
    LocalCopy::new(dir.clone()).save(&saved).unwrap();

    let mut fake = FakeConsul::start().await;
    let url = fake.url();
    fake.stop();
    let snap = empty_snapshot();
    let changes = Arc::new(AtomicUsize::new(0));
    let h = start(url, &dir, &snap, changes.clone());
    until("local copy served", Duration::from_secs(2), || {
        zone_records(&snap) == Some(4)
    })
    .await;
    assert!(!snap.load().overrides.is_empty());
    assert!(changes.load(Ordering::SeqCst) >= 1);
    until("consul_ok false", Duration::from_secs(2), || {
        !h.status().consul_ok
    })
    .await;
    // Still serving after several retries.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(zone_records(&snap), Some(4));
}

#[tokio::test]
async fn change_reaches_snapshot_under_1s() {
    let dir = tempdir("change");
    let fake = FakeConsul::start().await;
    let c = Client::new(fake.url(), None);
    seed(&c, 3).await;
    let snap = empty_snapshot();
    let h = start(fake.url(), &dir, &snap, Arc::new(AtomicUsize::new(0)));
    until("first sync", Duration::from_secs(2), || {
        zone_records(&snap) == Some(3)
    })
    .await;
    assert!(h.status().consul_ok);
    assert!(h.status().last_sync.is_some());

    let list = c.list("wf/zones/", None).await.unwrap();
    let idx = list.entries[0].modify_index;
    assert!(
        c.cas_put("wf/zones/example.test", zone_text(4).as_bytes(), 0, idx)
            .await
            .unwrap()
    );
    let took = until("change applied", Duration::from_secs(1), || {
        zone_records(&snap) == Some(4)
    })
    .await;
    assert!(took < Duration::from_secs(1));
    // The local copy follows.
    let reloaded = LocalCopy::new(dir).load().unwrap().unwrap();
    assert_eq!(reloaded.zones.values().next().unwrap().record_count(), 4);
}

#[tokio::test]
async fn consul_outage_keeps_snapshot_and_reports() {
    let dir = tempdir("outage");
    let mut fake = FakeConsul::start().await;
    let c = Client::new(fake.url(), None);
    seed(&c, 3).await;
    let snap = empty_snapshot();
    let h = start(fake.url(), &dir, &snap, Arc::new(AtomicUsize::new(0)));
    until("first sync", Duration::from_secs(2), || {
        zone_records(&snap) == Some(3)
    })
    .await;
    fake.stop();
    until("consul_ok false", Duration::from_secs(3), || {
        !h.status().consul_ok
    })
    .await;
    assert_eq!(zone_records(&snap), Some(3));
    assert!(!snap.load().overrides.is_empty());
}

#[tokio::test]
async fn index_going_backwards_resets_to_zero() {
    let dir = tempdir("backwards");
    let fake = FakeConsul::start().await;
    let c = Client::new(fake.url(), None);
    seed(&c, 3).await;
    // Push the index up so that halving it is a real drop.
    for i in 0..10 {
        c.cas_put(&format!("wf/nodes/x{i}"), b"{}", 0, 0)
            .await
            .unwrap();
    }
    let snap = empty_snapshot();
    let h = start(fake.url(), &dir, &snap, Arc::new(AtomicUsize::new(0)));
    until("first sync", Duration::from_secs(2), || {
        zone_records(&snap) == Some(3)
    })
    .await;
    let before = h.status().index;
    fake.restart_with_lower_index();
    until("index follows the drop", Duration::from_secs(2), || {
        h.status().index < before
    })
    .await;
    assert!(h.status().consul_ok);
    // The syncer still sees later changes: the full read re-armed the watch.
    let list = c.list("wf/zones/", None).await.unwrap();
    assert!(
        c.cas_put(
            "wf/zones/example.test",
            zone_text(4).as_bytes(),
            0,
            list.entries[0].modify_index
        )
        .await
        .unwrap()
    );
    until("change after reset", Duration::from_secs(1), || {
        zone_records(&snap) == Some(4)
    })
    .await;
}

async fn node_entry(c: &Client) -> Option<(Vec<u8>, u64)> {
    let l = c.list("wf/nodes/node-a", None).await.ok()?;
    l.entries.first().map(|e| (e.value.clone(), e.modify_index))
}

#[tokio::test]
async fn node_status_key_written() {
    let dir = tempdir("node");
    let fake = FakeConsul::start().await;
    let c = Client::new(fake.url(), None);
    seed(&c, 3).await;
    let snap = empty_snapshot();
    let _h = start(fake.url(), &dir, &snap, Arc::new(AtomicUsize::new(0)));
    let t = Instant::now();
    let first = loop {
        if let Some(e) = node_entry(&c).await {
            break e;
        }
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "node key never written"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let v: serde_json::Value = serde_json::from_slice(&first.0).unwrap();
    assert!(v["applied_index"].as_u64().unwrap() > 0);
    assert!(v["at"].as_u64().unwrap() > 0);
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    // The timer rewrites it.
    let t = Instant::now();
    loop {
        if node_entry(&c).await.unwrap().1 > first.1 {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "node key never rewritten"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn own_status_write_does_not_loop() {
    let dir = tempdir("noloop");
    let fake = FakeConsul::start().await;
    let c = Client::new(fake.url(), None);
    seed(&c, 3).await;
    let snap = empty_snapshot();
    let changes = Arc::new(AtomicUsize::new(0));
    let _h = start(fake.url(), &dir, &snap, changes.clone());
    until("first sync", Duration::from_secs(2), || {
        zone_records(&snap) == Some(3)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(changes.load(Ordering::SeqCst), 1);
}

fn tempdir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("wayfinder-sync-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn damaged_zone_file_is_skipped_on_load() {
    let dir = tempdir("damaged");
    let z = zone::parse("example.test.", &zone_text(4)).unwrap();
    let saved = Snapshot {
        overrides: Overrides::parse("192.0.2.9 box.example.test\n").unwrap(),
        zones: [(z.origin.clone(), z)].into_iter().collect(),
        shared: SharedConfig::parse(SHARED).unwrap(),
    };
    let local = LocalCopy::new(dir.clone());
    local.save(&saved).unwrap();
    std::fs::write(
        dir.join("zones").join("broken.example.net.db"),
        "garbage ((",
    )
    .unwrap();
    let loaded = local.load().unwrap().unwrap();
    assert_eq!(loaded.zones.len(), 1);
    assert!(!loaded.overrides.is_empty());
}

#[test]
fn unsafe_zone_name_does_not_stop_save() {
    let dir = tempdir("unsafe");
    let good = zone::parse("example.test.", &zone_text(2)).unwrap();
    let mut bad = zone::parse("example.net.", &zone_text(1)).unwrap();
    bad.origin = {
        let mut n =
            hickory_proto::rr::Name::from_labels([b"a/b".as_slice(), b"net".as_slice()]).unwrap();
        n.set_fqdn(true);
        n
    };
    let snap = Snapshot {
        overrides: Overrides::parse("192.0.2.9 box.example.test\n").unwrap(),
        zones: [(good.origin.clone(), good), (bad.origin.clone(), bad)]
            .into_iter()
            .collect(),
        shared: SharedConfig::parse(SHARED).unwrap(),
    };
    let local = LocalCopy::new(dir.clone());
    assert!(local.save(&snap).is_err());
    let loaded = local.load().unwrap().unwrap();
    assert_eq!(loaded.zones.len(), 1);
    assert!(!loaded.overrides.is_empty());
}
