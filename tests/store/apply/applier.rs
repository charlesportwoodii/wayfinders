use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use wayfinder::config::SharedConfig;
use wayfinder::consul::{KvEntry, KvList};
use wayfinder::dns::Snapshot;
use wayfinder::overrides::Overrides;
use wayfinder::store::{Applier, ProblemKind, SeenMap};
use wayfinder::zone::Zone;

const DAY: u64 = 86_400;
const PREFIX: &str = "wayfinder/";

fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000)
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

const SHARED: &str = "default {\n  upstream {\n    address = \"198.51.100.1:53\"\n  }\n}\n";

fn entry(key: &str, value: &str, flags: u64) -> KvEntry {
    KvEntry {
        key: format!("{PREFIX}{key}"),
        value: value.as_bytes().to_vec(),
        flags,
        modify_index: 5,
    }
}

fn kv(entries: Vec<KvEntry>) -> KvList {
    KvList { index: 10, entries }
}

fn snapshot(zone_records: Option<usize>, overrides: &str, shared: &str) -> Snapshot {
    let mut zones = BTreeMap::new();
    if let Some(n) = zone_records {
        let z = Zone::parse("example.test.", &zone_text(n)).unwrap();
        zones.insert(z.origin.clone(), z);
    }
    Snapshot {
        overrides: Overrides::parse(overrides).unwrap(),
        zones,
        shared: SharedConfig::parse(shared).unwrap(),
    }
}

fn zone_count(s: &Snapshot) -> Option<usize> {
    s.zones.values().next().map(|z| z.record_count())
}

const HOSTS: &str = "192.0.2.9 box.example.test\n";

#[test]
fn new_zone_applied() {
    let cur = snapshot(None, HOSTS, SHARED);
    let list = kv(vec![
        entry("zones/example.test", &zone_text(3), 0),
        entry("overrides", HOSTS, 0),
        entry("shared.hcl", SHARED, 0),
        entry("history/zones/example.test/1", "old", 0),
        entry("nodes/a", "{}", 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(out.changed);
    assert!(out.problems.is_empty(), "{:?}", out.problems);
    assert_eq!(zone_count(&out.snapshot), Some(3));
}

#[test]
fn unparseable_zone_keeps_last_good() {
    let cur = snapshot(Some(3), HOSTS, SHARED);
    let list = kv(vec![
        entry("zones/example.test", "this is not a zone ((", 0),
        entry("overrides", HOSTS, 0),
        entry("shared.hcl", SHARED, 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(!out.changed);
    assert_eq!(zone_count(&out.snapshot), Some(3));
    assert_eq!(out.problems.len(), 1);
    assert_eq!(out.problems[0].kind, ProblemKind::ParseFailed);
    assert!(out.problems[0].key.ends_with("zones/example.test"));
}

#[test]
fn zone_removed_without_tombstone_kept() {
    let cur = snapshot(Some(3), HOSTS, SHARED);
    let list = kv(vec![
        entry("overrides", HOSTS, 0),
        entry("shared.hcl", SHARED, 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(!out.changed);
    assert_eq!(zone_count(&out.snapshot), Some(3));
    assert!(
        out.problems
            .iter()
            .any(|p| p.kind == ProblemKind::DeleteWithoutTombstone)
    );
}

fn ms_ago(days: u64) -> String {
    let t = now() - Duration::from_secs(days * DAY);
    t.duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
        .to_string()
}

#[test]
fn zone_removed_with_tombstone_applied() {
    let cur = snapshot(Some(3), HOSTS, SHARED);
    let list = kv(vec![
        entry("deleted/example.test", &ms_ago(1), 0),
        entry("overrides", HOSTS, 0),
        entry("shared.hcl", SHARED, 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(out.changed);
    assert!(out.snapshot.zones.is_empty());
    assert!(out.problems.is_empty(), "{:?}", out.problems);
}

#[test]
fn overrides_emptied_without_flag_kept() {
    let cur = snapshot(Some(3), HOSTS, SHARED);
    let list = kv(vec![
        entry("zones/example.test", &zone_text(3), 0),
        entry("overrides", "# nothing\n", 0),
        entry("shared.hcl", SHARED, 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(!out.changed);
    assert!(!out.snapshot.overrides.is_empty());
    assert!(
        out.problems
            .iter()
            .any(|p| p.kind == ProblemKind::EmptyWithoutFlag)
    );
}

#[test]
fn overrides_emptied_with_flag_2_applied() {
    let cur = snapshot(Some(3), HOSTS, SHARED);
    let list = kv(vec![
        entry("zones/example.test", &zone_text(3), 0),
        entry("overrides", "# nothing\n", 2),
        entry("shared.hcl", SHARED, 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(out.changed);
    assert!(out.snapshot.overrides.is_empty());
    assert!(out.problems.is_empty(), "{:?}", out.problems);
}

#[test]
fn shared_missing_kept() {
    let cur = snapshot(Some(3), HOSTS, SHARED);
    let list = kv(vec![
        entry("zones/example.test", &zone_text(3), 0),
        entry("overrides", HOSTS, 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(!out.changed);
    assert_eq!(out.snapshot.shared.default_upstreams.len(), 1);
    assert!(out.problems.iter().any(|p| p.key.ends_with("shared.hcl")));
}

#[test]
fn shared_with_no_default_upstreams_kept_without_flag_2() {
    let cur = snapshot(Some(3), HOSTS, SHARED);
    let list = kv(vec![
        entry("zones/example.test", &zone_text(3), 0),
        entry("overrides", HOSTS, 0),
        entry("shared.hcl", "cache {\n  size = 10\n}\n", 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(!out.changed);
    assert_eq!(out.snapshot.shared.default_upstreams.len(), 1);
    let flagged = kv(vec![
        entry("zones/example.test", &zone_text(3), 0),
        entry("overrides", HOSTS, 0),
        entry("shared.hcl", "cache {\n  size = 10\n}\n", 2),
    ]);
    let out = Applier::apply(&cur, &flagged, PREFIX, now());
    assert!(out.changed);
    assert!(out.snapshot.shared.default_upstreams.is_empty());
}

#[test]
fn bulk_removal_without_flag_1_held() {
    let cur = snapshot(Some(10), HOSTS, SHARED);
    let list = kv(vec![
        entry("zones/example.test", &zone_text(4), 0),
        entry("overrides", HOSTS, 0),
        entry("shared.hcl", SHARED, 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(!out.changed);
    assert_eq!(zone_count(&out.snapshot), Some(10));
    assert_eq!(out.problems.len(), 1);
    assert_eq!(out.problems[0].kind, ProblemKind::BulkWithoutFlag);
}

#[test]
fn bulk_removal_with_flag_1_applied() {
    let cur = snapshot(Some(10), HOSTS, SHARED);
    let list = kv(vec![
        entry("zones/example.test", &zone_text(4), 1),
        entry("overrides", HOSTS, 0),
        entry("shared.hcl", SHARED, 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(out.changed);
    assert_eq!(zone_count(&out.snapshot), Some(4));
    assert!(out.problems.is_empty());
}

#[test]
fn removing_half_or_fewer_is_not_bulk() {
    let cur = snapshot(Some(10), HOSTS, SHARED);
    let list = kv(vec![
        entry("zones/example.test", &zone_text(5), 0),
        entry("overrides", HOSTS, 0),
        entry("shared.hcl", SHARED, 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(out.changed);
    assert_eq!(zone_count(&out.snapshot), Some(5));
}

#[test]
fn local_zone_missing_with_expired_tombstone_flagged() {
    let cur = snapshot(Some(3), HOSTS, SHARED);
    let list = kv(vec![
        entry("deleted/example.test", &ms_ago(31), 0),
        entry("overrides", HOSTS, 0),
        entry("shared.hcl", SHARED, 0),
    ]);
    let out = Applier::apply(&cur, &list, PREFIX, now());
    assert!(!out.changed);
    assert_eq!(zone_count(&out.snapshot), Some(3));
    assert!(
        out.problems
            .iter()
            .any(|p| p.kind == ProblemKind::MissingFromConsul)
    );
}

#[test]
fn whole_prefix_wipe_is_held_entirely() {
    let cur = snapshot(Some(3), HOSTS, SHARED);
    let out = Applier::apply(&cur, &kv(vec![entry("nodes/a", "{}", 0)]), PREFIX, now());
    assert!(!out.changed);
    assert_eq!(zone_count(&out.snapshot), Some(3));
    assert!(!out.snapshot.overrides.is_empty());
    assert!(!out.problems.is_empty());
}

#[test]
fn empty_kv_on_empty_snapshot_is_quiet() {
    let cur = snapshot(None, "", "");
    let out = Applier::apply(&cur, &kv(vec![]), PREFIX, now());
    assert!(!out.changed);
}

#[test]
fn unsafe_zone_names_are_parse_failures() {
    let cur = snapshot(Some(3), HOSTS, SHARED);
    for key in [
        "zones/",
        "zones/../../etc",
        "zones/a/b",
        "zones/a\\b",
        "zones/.",
    ] {
        let list = kv(vec![
            entry(key, &zone_text(3), 0),
            entry("zones/example.test", &zone_text(3), 0),
            entry("overrides", HOSTS, 0),
            entry("shared.hcl", SHARED, 0),
        ]);
        let out = Applier::apply(&cur, &list, PREFIX, now());
        assert!(!out.changed, "{key}");
        assert_eq!(out.snapshot.zones.len(), 1, "{key}");
        assert!(
            out.problems
                .iter()
                .any(|p| p.kind == ProblemKind::ParseFailed && p.key.ends_with(key)),
            "{key}: {:?}",
            out.problems
        );
    }
}

#[test]
fn writer_style_names_are_accepted() {
    let cur = snapshot(None, "", "");
    for name in [
        "example.test",
        "consul",
        "168.192.in-addr.arpa",
        "_srv.example.net",
    ] {
        let list = kv(vec![
            entry(
                &format!("zones/{name}"),
                &zone_text(1).replace("example.test", name),
                0,
            ),
            entry("overrides", HOSTS, 0),
            entry("shared.hcl", SHARED, 0),
        ]);
        let out = Applier::apply(&cur, &list, PREFIX, now());
        assert!(
            !out.problems.iter().any(|p| p.key.ends_with(name)),
            "{name}: {:?}",
            out.problems
        );
    }
}

fn zone_entry(records: usize, flags: u64, index: u64) -> KvEntry {
    let mut e = entry("zones/example.test", &zone_text(records), flags);
    e.modify_index = index;
    e
}

fn zone_list(records: usize, flags: u64, index: u64) -> KvList {
    kv(vec![
        zone_entry(records, flags, index),
        entry("shared.hcl", SHARED, 0),
    ])
}

#[test]
fn missed_intermediate_save_holds_then_releases() {
    // The node serves 10 and never saw the KV value 6. KV is now 3 with no flag.
    let cur = snapshot(Some(10), "", SHARED);
    let out = Applier::apply_seen(&cur, &zone_list(3, 0, 20), PREFIX, now(), &SeenMap::new());
    assert!(
        out.problems
            .iter()
            .any(|p| p.kind == ProblemKind::BulkWithoutFlag)
    );
    assert_eq!(zone_count(&out.snapshot), Some(10));
    // The same KV value again (another key changed) stays held.
    let again = Applier::apply_seen(
        &out.snapshot,
        &zone_list(3, 0, 20),
        PREFIX,
        now(),
        &out.seen,
    );
    assert!(
        again
            .problems
            .iter()
            .any(|p| p.kind == ProblemKind::BulkWithoutFlag)
    );
    assert_eq!(zone_count(&again.snapshot), Some(10));
    // The writer's next save (3 -> 2, within half of the last KV value) releases it.
    let next = Applier::apply_seen(
        &again.snapshot,
        &zone_list(2, 0, 21),
        PREFIX,
        now(),
        &again.seen,
    );
    assert!(next.problems.is_empty(), "{:?}", next.problems);
    assert_eq!(zone_count(&next.snapshot), Some(2));
}

#[test]
fn held_zone_released_by_flag_1() {
    let cur = snapshot(Some(10), "", SHARED);
    let out = Applier::apply_seen(&cur, &zone_list(3, 0, 20), PREFIX, now(), &SeenMap::new());
    assert_eq!(zone_count(&out.snapshot), Some(10));
    let next = Applier::apply_seen(
        &out.snapshot,
        &zone_list(1, 1, 21),
        PREFIX,
        now(),
        &out.seen,
    );
    assert_eq!(zone_count(&next.snapshot), Some(1));
}

#[test]
fn node_that_saw_intermediate_value_applies() {
    // Served 10, the node saw KV 6, now KV 3: 6 -> 3 is exactly half, so it applies.
    let cur = snapshot(Some(10), "", SHARED);
    let six = Applier::apply_seen(&cur, &zone_list(6, 0, 19), PREFIX, now(), &SeenMap::new());
    assert_eq!(zone_count(&six.snapshot), Some(6));
    let three = Applier::apply_seen(
        &six.snapshot,
        &zone_list(3, 0, 20),
        PREFIX,
        now(),
        &six.seen,
    );
    assert!(three.problems.is_empty(), "{:?}", three.problems);
    assert_eq!(zone_count(&three.snapshot), Some(3));
}

#[test]
fn held_value_is_the_base_for_later_values() {
    // Held at 10 while KV says 6 -> held? 10 -> 6 is 40% cut: applies. Use 10 -> 4 held, then 4 -> 3.
    let cur = snapshot(Some(10), "", SHARED);
    let held = Applier::apply_seen(&cur, &zone_list(4, 0, 20), PREFIX, now(), &SeenMap::new());
    assert_eq!(zone_count(&held.snapshot), Some(10));
    let next = Applier::apply_seen(
        &held.snapshot,
        &zone_list(3, 0, 21),
        PREFIX,
        now(),
        &held.seen,
    );
    assert_eq!(zone_count(&next.snapshot), Some(3));
}
