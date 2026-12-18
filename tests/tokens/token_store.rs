use crate::support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use support::fake_consul::FakeConsul;
use support::test_dir::TestDir;
use wayfinder::config::SharedConfig;
use wayfinder::consul::{Client, KvEntry, KvList};
use wayfinder::dns::{SharedSnapshot, Snapshot};
use wayfinder::overrides::Overrides;
use wayfinder::store::{LocalCopy, ProblemKind, SyncHandle, SyncOptions, Syncer};
use wayfinder::tokens::{Access, TokenFormat, TokenStore};

const PREFIX: &str = "wf/";

fn record(name: &str, secret: &str, scopes: &[&str]) -> Vec<u8> {
    serde_json::json!({
        "name": name,
        "hash": TokenFormat::hash(secret),
        "scopes": scopes,
        "created_at": 1_797_465_600_000u64,
    })
    .to_string()
    .into_bytes()
}

fn entry(id: &str, value: Vec<u8>, index: u64) -> KvEntry {
    KvEntry {
        key: format!("{PREFIX}tokens/{id}"),
        value,
        flags: 0,
        modify_index: index,
    }
}

fn list(entries: Vec<KvEntry>) -> KvList {
    KvList { index: 10, entries }
}

fn secret(c: char) -> String {
    c.to_string().repeat(TokenFormat::SECRET_LEN)
}

#[test]
fn token_from_consul_verifies() {
    let dir = TestDir::new();
    let store = TokenStore::new_shared(dir.0.join("tokens.json"));
    let problems = store.apply(
        &list(vec![entry(
            "AAAAAAAA",
            record("ci-agent", &secret('a'), &["overrides:write"]),
            5,
        )]),
        PREFIX,
    );
    assert!(problems.is_empty());
    let good = TokenFormat::compose("AAAAAAAA", &secret('a'));
    let t = store.verify(&good).expect("token verifies");
    assert_eq!(t.id, "AAAAAAAA");
    assert_eq!(t.name, "ci-agent");
    assert!(t.scopes.can_overrides(Access::Write));
    assert!(
        store
            .verify(&TokenFormat::compose("AAAAAAAA", &secret('b')))
            .is_none()
    );
    assert!(
        store
            .verify(&TokenFormat::compose("BBBBBBBB", &secret('a')))
            .is_none()
    );
    assert!(store.verify("").is_none());
}

#[test]
fn revoked_token_stops_verifying_after_sync() {
    let dir = TestDir::new();
    let store = TokenStore::new_shared(dir.0.join("tokens.json"));
    store.apply(
        &list(vec![entry(
            "AAAAAAAA",
            record("a", &secret('a'), &["zones:read"]),
            5,
        )]),
        PREFIX,
    );
    let token = TokenFormat::compose("AAAAAAAA", &secret('a'));
    assert!(store.verify(&token).is_some());
    store.apply(&list(vec![]), PREFIX);
    assert!(store.verify(&token).is_none());
    assert!(store.list().is_empty());
}

#[test]
fn bad_token_entry_is_flagged_and_others_still_load() {
    let dir = TestDir::new();
    let store = TokenStore::new_shared(dir.0.join("tokens.json"));
    let problems = store.apply(
        &list(vec![
            entry("AAAAAAAA", b"not json".to_vec(), 5),
            entry("BBBBBBBB", record("b", &secret('b'), &["zones:fly"]), 6),
            entry("CCCCCCCC", record("c", &secret('c'), &["zones:read"]), 7),
        ]),
        PREFIX,
    );
    assert_eq!(problems.len(), 2);
    assert!(problems.iter().all(|p| p.kind == ProblemKind::ParseFailed));
    assert!(problems.iter().any(|p| p.key == "wf/tokens/AAAAAAAA"));
    assert!(
        store
            .verify(&TokenFormat::compose("CCCCCCCC", &secret('c')))
            .is_some()
    );
    assert_eq!(store.list().len(), 1);
}

#[test]
fn last_used_is_kept_per_token() {
    let dir = TestDir::new();
    let store = TokenStore::new_shared(dir.0.join("tokens.json"));
    store.touch("AAAAAAAA", 100);
    store.touch("AAAAAAAA", 50);
    store.touch("BBBBBBBB", 70);
    let used = store.last_used();
    assert_eq!(used.get("AAAAAAAA"), Some(&100));
    assert_eq!(used.get("BBBBBBBB"), Some(&70));
}

fn empty_snapshot() -> SharedSnapshot {
    Arc::new(ArcSwap::from_pointee(Snapshot {
        overrides: Overrides::default(),
        zones: Default::default(),
        shared: SharedConfig::parse("").unwrap(),
    }))
}

fn start(
    url: url::Url,
    dir: &TestDir,
    snap: &SharedSnapshot,
    changes: Arc<AtomicUsize>,
    tokens: Arc<TokenStore>,
) -> SyncHandle {
    Syncer::spawn_with(
        Client::new(url, None),
        PREFIX.into(),
        "node-a".into(),
        LocalCopy::new(dir.0.join("local")),
        snap.clone(),
        Arc::new(move |_| {
            changes.fetch_add(1, Ordering::SeqCst);
        }),
        Arc::new(|_: &[u8], _: &[u8]| {}),
        tokens,
        SyncOptions {
            node_status_every: Duration::from_millis(200),
            max_wait: Duration::from_secs(5),
            backoff_start: Duration::from_millis(50),
            backoff_max: Duration::from_millis(200),
        },
    )
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(10) {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}

#[tokio::test]
async fn token_change_does_not_swap_dns_snapshot() {
    let fake = FakeConsul::start().await;
    let client = Client::new(fake.url(), None);
    let dir = TestDir::new();
    let snap = empty_snapshot();
    let changes = Arc::new(AtomicUsize::new(0));
    let tokens = TokenStore::new_shared(dir.0.join("tokens.json"));
    let _h = start(fake.url(), &dir, &snap, changes.clone(), tokens.clone());
    assert!(
        client
            .cas_put("wf/overrides", b"192.0.2.9 box.example.test\n", 0, 0)
            .await
            .unwrap()
    );
    until("overrides applied", || !snap.load().overrides.is_empty()).await;
    let before = changes.load(Ordering::SeqCst);
    let swapped = snap.load_full();
    assert!(
        client
            .cas_put(
                "wf/tokens/AAAAAAAA",
                &record("a", &secret('a'), &["zones:read"]),
                0,
                0
            )
            .await
            .unwrap()
    );
    let token = TokenFormat::compose("AAAAAAAA", &secret('a'));
    until("token synced", || tokens.verify(&token).is_some()).await;
    assert_eq!(changes.load(Ordering::SeqCst), before);
    assert!(Arc::ptr_eq(&swapped, &snap.load_full()));
}

#[tokio::test]
async fn tokens_load_from_local_file_when_consul_is_down() {
    let dir = TestDir::new();
    let file = dir.0.join("tokens.json");
    {
        let fake = FakeConsul::start().await;
        let client = Client::new(fake.url(), None);
        assert!(
            client
                .cas_put(
                    "wf/tokens/AAAAAAAA",
                    &record("a", &secret('a'), &["zones:read"]),
                    0,
                    0
                )
                .await
                .unwrap()
        );
        let tokens = TokenStore::new_shared(file.clone());
        let h = start(
            fake.url(),
            &dir,
            &empty_snapshot(),
            Arc::new(AtomicUsize::new(0)),
            tokens.clone(),
        );
        let token = TokenFormat::compose("AAAAAAAA", &secret('a'));
        until("token synced", || tokens.verify(&token).is_some()).await;
        h.stop();
    }
    let mut down = FakeConsul::start().await;
    let url = down.url();
    down.stop();
    let tokens = TokenStore::new_shared(file);
    let _h = start(
        url,
        &dir,
        &empty_snapshot(),
        Arc::new(AtomicUsize::new(0)),
        tokens.clone(),
    );
    let token = TokenFormat::compose("AAAAAAAA", &secret('a'));
    until("token loaded from file", || tokens.verify(&token).is_some()).await;
}
