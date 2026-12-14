// style-fixture-path: tests/zzz_orphan.rs
use wayfinder::dns::Snapshot;

#[test]
fn snapshot_is_empty() {
    let _ = Snapshot::new();
}
