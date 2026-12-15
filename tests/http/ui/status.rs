use crate::support;

use hickory_proto::rr::Name;
use support::fake_consul::FakeConsul;
use support::fake_dns::FakeDns;
use support::fake_issuer::FakeIssuer;
use support::ui_harness::{PREFIX, UiHarness as Fixture};
use wayfinder::config::{CacheConfig, SharedConfig, Upstream};
use wayfinder::consul::TxnOp;
use wayfinder::store::SaveOutcome;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn node_json(at: u64) -> Vec<u8> {
    format!(r#"{{"applied_index":4242,"at":{at},"version":"9.9.9"}}"#).into_bytes()
}

fn upstream(addr: &str) -> Upstream {
    Fixture::upstream(addr)
}

fn plain_shared() -> SharedConfig {
    Fixture::plain_shared()
}

#[tokio::test]
async fn status_shows_peer_and_upstreams() {
    let shared = SharedConfig {
        forwards: vec![],
        default_upstreams: vec![
            upstream("198.51.100.1:53"),
            upstream("198.51.100.2:53"),
            upstream("198.51.100.3:53"),
            upstream("198.51.100.4:53"),
        ],
        cache: CacheConfig::default(),
    };
    let f = Fixture::start_with(FakeConsul::start().await, shared.clone()).await;
    assert!(matches!(
        f.writer.save_shared(&shared, 0).await.unwrap(),
        SaveOutcome::Saved { .. }
    ));
    let now = now_ms();
    f.client
        .txn(&[
            TxnOp::Set {
                key: format!("{PREFIX}nodes/node-b.example.test"),
                value: node_json(now - 12_000),
                flags: 0,
            },
            TxnOp::Set {
                key: format!("{PREFIX}nodes/node-a.example.test"),
                value: node_json(now),
                flags: 0,
            },
        ])
        .await
        .unwrap();

    // The first sync decides "Reachable"; wait for it.
    let mut page = f.page("/status").await;
    for _ in 0..100 {
        if page.contains("Reachable") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        page = f.page("/status").await;
    }
    assert!(page.contains("node-b.example.test"), "{page}");
    assert!(page.contains("4242"), "peer applied index");
    assert!(page.contains("Last seen"));
    assert!(
        ["12 s ago", "13 s ago", "14 s ago", "15 s ago"]
            .iter()
            .any(|t| page.contains(t)),
        "{page}"
    );
    assert_eq!(
        page.matches("node-a.example.test (this node)").count(),
        1,
        "this node is not a peer"
    );
    for n in 1..=4 {
        assert!(page.contains(&format!("198.51.100.{n}:53")), "upstream {n}");
    }
    assert!(page.contains("Reachable"));
    assert!(page.contains("Applied index") && page.contains("Last sync"));
    assert!(page.contains("Listeners on this node"));
    assert!(
        page.contains("DNS over UDP") && page.contains("127.0.0.1:5353"),
        "{page}"
    );
}

/// Writes the rendered status page to `$WAYFINDER_PAGE_DUMP` (for the screenshot proof): one
/// peer, four upstreams of which one is down, and one problem. Does nothing without the variable.
#[tokio::test]
async fn dump_status_page_when_asked() {
    let Ok(path) = std::env::var("WAYFINDER_PAGE_DUMP") else {
        return;
    };
    // Three upstreams that answer and one that does not.
    let live = [
        FakeDns::start(vec![]).await,
        FakeDns::start(vec![]).await,
        FakeDns::start(vec![]).await,
    ];
    let at = |i: usize| upstream(&live[i].addr().to_string());
    let mut shared = plain_shared();
    shared.default_upstreams = vec![at(0), at(1), upstream("127.0.0.1:9")];
    shared.forwards = vec![wayfinder::config::ForwardZone {
        name: Name::from_ascii("lexa.example.test").unwrap(),
        upstreams: vec![at(2)],
    }];
    let f = Fixture::start_with(FakeConsul::start().await, shared.clone()).await;
    f.writer.save_shared(&shared, 0).await.unwrap();
    f.client
        .txn(&[TxnOp::Set {
            key: format!("{PREFIX}nodes/node-b.example.test"),
            value: node_json(now_ms() - 12_000),
            flags: 0,
        }])
        .await
        .unwrap();
    f.client
        .cas_put(&format!("{PREFIX}overrides"), b"not an ip address\n", 0, 0)
        .await
        .unwrap();
    let probe = f.pools.spawn_health(std::time::Duration::from_millis(100));
    let mut page = String::new();
    for _ in 0..100 {
        page = f.page("/status").await;
        if page.contains("wf/overrides") && page.matches("dot bad").count() == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    probe.abort();
    std::fs::write(path, page).unwrap();
}

/// The status page once the first sync has run.
async fn synced_page(f: &Fixture) -> String {
    let mut page = f.page("/status").await;
    for _ in 0..100 {
        if page.contains("Reachable") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        page = f.page("/status").await;
    }
    page
}

fn day(t: std::time::SystemTime) -> String {
    use chrono::Datelike;
    let secs = t.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let d = chrono::DateTime::from_timestamp(secs, 0).unwrap();
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

fn install(f: &Fixture, start_days: i64, end_days: i64) {
    let (cert, key) = FakeIssuer::pair(
        &["dns.example.test", "alt.example.test"],
        start_days,
        end_days,
    );
    f.certs
        .install_pem(cert.as_bytes(), key.as_bytes())
        .unwrap();
}

#[tokio::test]
async fn status_shows_certificate_names_and_expiry() {
    let f = Fixture::start_with(FakeConsul::start().await, plain_shared()).await;
    install(&f, -1, 89);
    f.client
        .cas_put(
            &format!("{PREFIX}acme/issued"),
            br#"{"node":"node-b.example.test","at_ms":1}"#,
            0,
            0,
        )
        .await
        .unwrap();
    let page = synced_page(&f).await;
    assert!(page.contains("Certificate"), "{page}");
    assert!(
        page.contains("alt.example.test, dns.example.test"),
        "{page}"
    );
    assert!(page.contains("Expires"));
    assert!(
        page.contains(&day(f.certs.info().unwrap().not_after)),
        "{page}"
    );
    assert!(page.contains("Issued by"));
    assert!(page.contains("node-b.example.test"));
    assert!(
        page.contains(r#"<span class="pill ok">Valid</span>"#),
        "{page}"
    );
}

#[tokio::test]
async fn status_shows_no_certificate() {
    let f = Fixture::start_with(FakeConsul::start().await, plain_shared()).await;
    let page = synced_page(&f).await;
    assert!(page.contains("None yet"), "{page}");
    assert!(
        page.contains(r#"<span class="pill bad">No certificate</span>"#),
        "{page}"
    );
}

#[tokio::test]
async fn status_shows_expired_certificate() {
    let f = Fixture::start_with(FakeConsul::start().await, plain_shared()).await;
    install(&f, -100, -10);
    let page = synced_page(&f).await;
    assert!(
        page.contains(r#"<span class="pill bad">Expired</span>"#),
        "{page}"
    );
}

#[tokio::test]
async fn status_shows_last_renewal_error() {
    let f = Fixture::start_with(FakeConsul::start().await, plain_shared()).await;
    install(&f, -70, 20);
    let backoff = r#"{"failures":2,"next_at_ms":1,"last_error":"cloudflare: token refused","node":"node-b.example.test"}"#;
    f.client
        .cas_put(&format!("{PREFIX}acme/backoff"), backoff.as_bytes(), 0, 0)
        .await
        .unwrap();
    let page = synced_page(&f).await;
    assert!(
        page.contains(
            r#"<span class="pill warn">Renewal failed: cloudflare: token refused</span>"#
        ),
        "{page}"
    );
}

#[tokio::test]
async fn status_shows_renewal_error_with_no_certificate() {
    let f = Fixture::start_with(FakeConsul::start().await, plain_shared()).await;
    let backoff = r#"{"failures":1,"next_at_ms":1,"last_error":"cloudflare: token refused","node":"node-a.example.test"}"#;
    f.client
        .cas_put(&format!("{PREFIX}acme/backoff"), backoff.as_bytes(), 0, 0)
        .await
        .unwrap();
    let page = synced_page(&f).await;
    assert!(
        page.contains(r#"<span class="pill bad">No certificate. Renewal failed: cloudflare: token refused</span>"#),
        "{page}"
    );
}
