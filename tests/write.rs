mod support;

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use chrono::NaiveDate;
use hickory_proto::rr::Name;
use support::fake_consul::FakeConsul;
use wayfinder::consul::{Client, KvList};
use wayfinder::overrides::Overrides;
use wayfinder::store::write::{SaveOutcome, Writer};
use wayfinder::zone::{self, Zone};

const PREFIX: &str = "wf/";

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 6).unwrap()
}

fn name() -> Name {
    Name::from_ascii("Example.test.").unwrap()
}

fn zone_text(records: usize) -> String {
    let mut t = String::from(
        "$ORIGIN example.test.\n$TTL 300\n@ IN SOA ns.example.test. admin.example.test. ( 1 3600 600 86400 300 )\n",
    );
    for i in 0..records {
        t.push_str(&format!("h{i} IN A 192.0.2.{}\n", i + 1));
    }
    t
}

fn zone_of(records: usize) -> Zone {
    zone::parse("example.test.", &zone_text(records)).unwrap()
}

fn setup(fake: &FakeConsul) -> (Writer, Client) {
    let client = Client::new(fake.url(), None);
    (Writer::new(client.clone(), PREFIX.into()), client)
}

async fn all(client: &Client) -> KvList {
    client.list(PREFIX, None).await.unwrap()
}

fn find<'a>(l: &'a KvList, key: &str) -> Option<&'a wayfinder::consul::KvEntry> {
    l.entries.iter().find(|e| e.key == key)
}

fn history_keys(l: &KvList) -> usize {
    l.entries
        .iter()
        .filter(|e| e.key.starts_with("wf/history/"))
        .count()
}

async fn create(w: &Writer, records: usize) -> u64 {
    let out = w.create_zone(&name(), zone_of(records)).await.unwrap();
    let SaveOutcome::Saved { index } = out else {
        panic!("create gave {out:?}")
    };
    index
}

#[tokio::test]
async fn save_bumps_serial() {
    let fake = FakeConsul::start().await;
    let (w, client) = setup(&fake);
    let idx = create(&w, 2).await;
    let out = w
        .save_zone(&name(), zone_of(3), idx, false, today())
        .await
        .unwrap();
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    let l = all(&client).await;
    let e = find(&l, "wf/zones/example.test").unwrap();
    let z = zone::parse("example.test.", std::str::from_utf8(&e.value).unwrap()).unwrap();
    assert_eq!(z.soa.serial, 2);
    assert_eq!(z.record_count(), 3);
    if let SaveOutcome::Saved { index } = out {
        assert_eq!(index, e.modify_index);
    }
}

#[tokio::test]
async fn stale_index_is_conflict_and_nothing_written() {
    let fake = FakeConsul::start().await;
    let (w, client) = setup(&fake);
    let idx = create(&w, 2).await;
    w.save_zone(&name(), zone_of(3), idx, false, today())
        .await
        .unwrap();
    let before = all(&client).await;
    let out = w
        .save_zone(&name(), zone_of(4), idx, false, today())
        .await
        .unwrap();
    let current = find(&before, "wf/zones/example.test").unwrap().modify_index;
    assert_eq!(
        out,
        SaveOutcome::Conflict {
            current_index: current
        }
    );
    assert_eq!(all(&client).await, before);
}

#[tokio::test]
async fn invalid_zone_rejected_before_write() {
    let fake = FakeConsul::start().await;
    let (w, client) = setup(&fake);
    let mut text = zone_text(0);
    text.push_str("www IN CNAME a.example.test.\nwww IN A 192.0.2.9\n");
    let bad = zone::parse("example.test.", &text).unwrap();
    let out = w.create_zone(&name(), bad.clone()).await.unwrap();
    assert!(
        matches!(out, SaveOutcome::Invalid(ref i) if !i.is_empty()),
        "{out:?}"
    );
    let out = w.save_zone(&name(), bad, 0, false, today()).await.unwrap();
    assert!(matches!(out, SaveOutcome::Invalid(_)), "{out:?}");
    assert!(all(&client).await.entries.is_empty());
}

#[tokio::test]
async fn bulk_removal_needs_confirm() {
    let fake = FakeConsul::start().await;
    let (w, client) = setup(&fake);
    let idx = create(&w, 10).await;
    let before = all(&client).await;
    let out = w
        .save_zone(&name(), zone_of(2), idx, false, today())
        .await
        .unwrap();
    assert_eq!(
        out,
        SaveOutcome::NeedsBulkConfirm {
            removed: 8,
            total: 10
        }
    );
    assert_eq!(all(&client).await, before);
}

#[tokio::test]
async fn with_confirm_sets_flag_1() {
    let fake = FakeConsul::start().await;
    let (w, client) = setup(&fake);
    let idx = create(&w, 10).await;
    let out = w
        .save_zone(&name(), zone_of(2), idx, true, today())
        .await
        .unwrap();
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    let l = all(&client).await;
    assert_eq!(find(&l, "wf/zones/example.test").unwrap().flags, 1);
    // A small change with confirm set does not carry the flag.
    let idx = find(&l, "wf/zones/example.test").unwrap().modify_index;
    w.save_zone(&name(), zone_of(2), idx, true, today())
        .await
        .unwrap();
    let l = all(&client).await;
    assert_eq!(find(&l, "wf/zones/example.test").unwrap().flags, 0);
}

#[tokio::test]
async fn history_written_and_pruned_to_50() {
    let fake = FakeConsul::start().await;
    let (_, client) = setup(&fake);
    // A fixed clock makes every save land in the same millisecond.
    let w = Writer::with_clock(
        client.clone(),
        PREFIX.into(),
        Arc::new(|| UNIX_EPOCH + Duration::from_millis(1_800_000_000_000)),
    );
    let mut idx = create(&w, 1).await;
    for _ in 0..55 {
        let SaveOutcome::Saved { index } = w
            .save_zone(&name(), zone_of(1), idx, false, today())
            .await
            .unwrap()
        else {
            panic!("save failed")
        };
        idx = index;
    }
    let h = w.history("zones/example.test").await.unwrap();
    assert_eq!(h.len(), 50);
    assert!(h.windows(2).all(|p| p[0].at > p[1].at), "newest first");
    // Each save writes serial 2 (the zone passed in has serial 1); the newest entry holds it.
    let newest = zone::parse("example.test.", std::str::from_utf8(&h[0].value).unwrap()).unwrap();
    assert_eq!(newest.soa.serial, 2);
    assert_eq!(history_keys(&all(&client).await), 50);
}

#[tokio::test]
async fn restore_writes_old_value_as_new_save() {
    let fake = FakeConsul::start().await;
    let (w, client) = setup(&fake);
    let idx = create(&w, 2).await;
    let SaveOutcome::Saved { index } = w
        .save_zone(&name(), zone_of(3), idx, false, today())
        .await
        .unwrap()
    else {
        panic!()
    };
    let h = w.history("zones/example.test").await.unwrap();
    assert_eq!(h.len(), 1);
    let out = w
        .restore("zones/example.test", h[0].at, index)
        .await
        .unwrap();
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    let l = all(&client).await;
    let e = find(&l, "wf/zones/example.test").unwrap();
    let restored = zone::parse("example.test.", std::str::from_utf8(&e.value).unwrap()).unwrap();
    let old = zone::parse("example.test.", std::str::from_utf8(&h[0].value).unwrap()).unwrap();
    // Live serial before the restore was 2; the restored zone must go past it.
    assert!(restored.soa.serial > 2, "serial {}", restored.soa.serial);
    assert_eq!(restored.record_count(), old.record_count());
    // The restore kept the 3-record value in its own history entry.
    assert_eq!(w.history("zones/example.test").await.unwrap().len(), 2);
    // A stale index is refused.
    let out = w
        .restore("zones/example.test", h[0].at, index)
        .await
        .unwrap();
    assert!(matches!(out, SaveOutcome::Conflict { .. }), "{out:?}");
}

#[tokio::test]
async fn delete_writes_tombstone_atomically() {
    let fake = FakeConsul::start().await;
    let (_, client) = setup(&fake);
    let w = Writer::with_clock(
        client.clone(),
        PREFIX.into(),
        Arc::new(|| UNIX_EPOCH + Duration::from_millis(1_800_000_000_000)),
    );
    let idx = create(&w, 2).await;
    let old = find(&all(&client).await, "wf/zones/example.test")
        .unwrap()
        .value
        .clone();
    // A stale delete writes nothing.
    let before = all(&client).await;
    let out = w.delete_zone(&name(), idx + 100).await.unwrap();
    assert!(matches!(out, SaveOutcome::Conflict { .. }), "{out:?}");
    assert_eq!(all(&client).await, before);

    let out = w.delete_zone(&name(), idx).await.unwrap();
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    let l = all(&client).await;
    assert!(find(&l, "wf/zones/example.test").is_none());
    let t = find(&l, "wf/deleted/example.test").unwrap();
    assert_eq!(t.value, b"1800000000000");
    let h = w.history("zones/example.test").await.unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].value, old);
}

#[tokio::test]
async fn create_clears_tombstone() {
    let fake = FakeConsul::start().await;
    let (w, client) = setup(&fake);
    let idx = create(&w, 2).await;
    w.delete_zone(&name(), idx).await.unwrap();
    assert!(find(&all(&client).await, "wf/deleted/example.test").is_some());
    create(&w, 2).await;
    let l = all(&client).await;
    assert!(find(&l, "wf/deleted/example.test").is_none());
    assert!(find(&l, "wf/zones/example.test").is_some());
    // Creating over an existing zone is a conflict.
    let out = w.create_zone(&name(), zone_of(2)).await.unwrap();
    assert!(matches!(out, SaveOutcome::Conflict { .. }), "{out:?}");
}

#[tokio::test]
async fn tombstones_pruned_after_30_days() {
    let fake = FakeConsul::start().await;
    let (w, client) = setup(&fake);
    let day = 86_400_000u64;
    let now_ms = 1_800_000_000_000u64;
    client
        .cas_put(
            "wf/deleted/old.test",
            (now_ms - 31 * day).to_string().as_bytes(),
            0,
            0,
        )
        .await
        .unwrap();
    client
        .cas_put(
            "wf/deleted/new.test",
            (now_ms - 29 * day).to_string().as_bytes(),
            0,
            0,
        )
        .await
        .unwrap();
    w.prune_tombstones(UNIX_EPOCH + Duration::from_millis(now_ms))
        .await
        .unwrap();
    let l = all(&client).await;
    assert!(find(&l, "wf/deleted/old.test").is_none());
    assert!(find(&l, "wf/deleted/new.test").is_some());
}

#[tokio::test]
async fn empty_overrides_needs_confirm_sets_flag_2() {
    let fake = FakeConsul::start().await;
    let (w, client) = setup(&fake);
    let full = Overrides::parse("192.0.2.1 a.example.test\n192.0.2.2 b.example.test\n").unwrap();
    let out = w.save_overrides(&full, 0, false).await.unwrap();
    let SaveOutcome::Saved { index } = out else {
        panic!("{out:?}")
    };
    let empty = Overrides::default();
    let out = w.save_overrides(&empty, index, false).await.unwrap();
    assert_eq!(
        out,
        SaveOutcome::NeedsBulkConfirm {
            removed: 2,
            total: 2
        }
    );
    assert_eq!(history_keys(&all(&client).await), 0);
    let out = w.save_overrides(&empty, index, true).await.unwrap();
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    let l = all(&client).await;
    assert_eq!(find(&l, "wf/overrides").unwrap().flags, 2);
    assert_eq!(history_keys(&l), 1);
}

#[tokio::test]
async fn shared_save_validates_and_writes() {
    use wayfinder::config::SharedConfig;
    let fake = FakeConsul::start().await;
    let (w, client) = setup(&fake);
    let bad = SharedConfig::parse("").unwrap();
    let out = w.save_shared(&bad, 0).await.unwrap();
    assert!(matches!(out, SaveOutcome::Invalid(_)), "{out:?}");
    assert!(all(&client).await.entries.is_empty());
    let good =
        SharedConfig::parse("default {\n  upstream {\n    address = \"198.51.100.1:53\"\n  }\n}\n")
            .unwrap();
    let out = w.save_shared(&good, 0).await.unwrap();
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    assert!(find(&all(&client).await, "wf/shared.hcl").is_some());
}

#[tokio::test]
async fn read_returns_value_and_index() {
    let fake = FakeConsul::start().await;
    let (w, _) = setup(&fake);
    assert_eq!(w.read("zones/example.test").await.unwrap(), None);
    let idx = create(&w, 1).await;
    let (v, i) = w.read("zones/example.test").await.unwrap().unwrap();
    assert_eq!(i, idx);
    assert!(!v.is_empty());
}
