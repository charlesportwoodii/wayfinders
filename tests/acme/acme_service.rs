use crate::support;

use std::sync::Arc;
use std::time::Duration;

use support::fake_consul::FakeConsul;
use support::fake_issuer::FakeIssuer;
use wayfinder::acme::{AcmeService, AcmeStatus, AcmeTiming, CheckOutcome};
use wayfinder::consul::Client;
use wayfinder::tls::CertInfo;

const NAME: &str = "dns.example.test";

fn timing() -> AcmeTiming {
    AcmeTiming {
        session_renew_every: Duration::from_millis(100),
        lock_delay: Duration::ZERO,
        ..AcmeTiming::default()
    }
}

fn service(fake: &FakeConsul, node: &str, issuer: Arc<FakeIssuer>) -> AcmeService {
    AcmeService::new(
        Client::new(fake.url(), None),
        "wf/".into(),
        node.into(),
        vec![NAME.into()],
        issuer,
        timing(),
        AcmeStatus::new_shared(),
    )
}

async fn put(fake: &FakeConsul, key: &str, value: &[u8]) {
    let c = Client::new(fake.url(), None);
    let idx = c.get(key).await.unwrap().map_or(0, |e| e.modify_index);
    assert!(c.cas_put(key, value, 0, idx).await.unwrap());
}

async fn until_locked_by(fake: &FakeConsul, node: &str) {
    for _ in 0..200 {
        if fake.get("wf/acme/lock").as_deref() == Some(node.as_bytes()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{node} never took the lock");
}

fn issued_by(fake: &FakeConsul) -> String {
    let v: serde_json::Value =
        serde_json::from_slice(&fake.get("wf/acme/issued").unwrap()).unwrap();
    v["node"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn two_nodes_due_only_one_issues() {
    let fake = FakeConsul::start().await;
    let issuer = Arc::new(FakeIssuer::new().with_delay(Duration::from_millis(300)));
    let a = service(&fake, "node-a", issuer.clone());
    let b = service(&fake, "node-b", issuer.clone());
    let (ra, rb) = tokio::join!(a.check_once(), b.check_once());

    let (winner, other) = match (&ra, &rb) {
        (CheckOutcome::Issued, o) => ("node-a", o),
        (o, CheckOutcome::Issued) => ("node-b", o),
        _ => panic!("no node issued: {ra:?} {rb:?}"),
    };
    assert!(
        matches!(other, CheckOutcome::LockBusy | CheckOutcome::RenewedByOther),
        "{other:?}"
    );
    assert_eq!(issuer.calls(), 1);
    let cert = fake.get("wf/tls/cert").unwrap();
    assert_eq!(CertInfo::parse(&cert).unwrap().names, vec![NAME]);
    assert!(fake.get("wf/tls/key").is_some());
    assert_eq!(fake.get("wf/acme/account").unwrap(), b"account-1");
    assert_eq!(issued_by(&fake), winner);
}

#[tokio::test]
async fn dead_holder_lets_other_issue() {
    let fake = FakeConsul::start().await;
    let a = Arc::new(service(
        &fake,
        "node-a",
        Arc::new(FakeIssuer::new().hanging()),
    ));
    let stuck = {
        let a = a.clone();
        tokio::spawn(async move { a.check_once().await })
    };
    until_locked_by(&fake, "node-a").await;

    let b = service(&fake, "node-b", Arc::new(FakeIssuer::new()));
    assert_eq!(b.check_once().await, CheckOutcome::LockBusy);
    fake.expire_sessions();
    assert_eq!(b.check_once().await, CheckOutcome::Issued);
    assert_eq!(issued_by(&fake), "node-b");
    stuck.abort();
}

#[tokio::test]
async fn lost_session_cannot_write() {
    let fake = FakeConsul::start().await;
    let issuer = Arc::new(FakeIssuer::new().with_delay(Duration::from_millis(500)));
    let a = Arc::new(service(&fake, "node-a", issuer));
    let run = {
        let a = a.clone();
        tokio::spawn(async move { a.check_once().await })
    };
    until_locked_by(&fake, "node-a").await;
    fake.expire_sessions();

    let outcome = run.await.unwrap();
    assert!(matches!(outcome, CheckOutcome::Failed(_)), "{outcome:?}");
    assert!(fake.get("wf/tls/cert").is_none());
    assert!(fake.get("wf/acme/issued").is_none());
}

#[tokio::test]
async fn fresh_cert_after_lock_is_renewed_by_other() {
    let fake = FakeConsul::start().await;
    let (fresh, _) = FakeIssuer::pair(&[NAME], -1, 89);
    fake.write_before_next_acquire("wf/tls/cert", fresh.as_bytes());
    let issuer = Arc::new(FakeIssuer::new());
    let a = service(&fake, "node-a", issuer.clone());

    assert_eq!(a.check_once().await, CheckOutcome::RenewedByOther);
    assert_eq!(issuer.calls(), 0);
    assert_eq!(fake.get("wf/tls/cert").unwrap(), fresh.as_bytes());
}

#[tokio::test]
async fn names_differ_does_not_issue() {
    let fake = FakeConsul::start().await;
    let issuer = Arc::new(FakeIssuer::new());
    let a = service(&fake, "node-a", issuer.clone());

    let (fresh, _) = FakeIssuer::pair(&["other.example.test"], -1, 89);
    put(&fake, "wf/tls/cert", fresh.as_bytes()).await;
    assert_eq!(a.check_once().await, CheckOutcome::NamesDiffer);

    // Even when it is expired
    let (expired, _) = FakeIssuer::pair(&["other.example.test"], -100, -10);
    put(&fake, "wf/tls/cert", expired.as_bytes()).await;
    assert_eq!(a.check_once().await, CheckOutcome::NamesDiffer);

    assert_eq!(issuer.calls(), 0);
    assert_eq!(fake.session_creates(), 0);
}

#[tokio::test]
async fn failure_writes_shared_backoff_and_blocks_other_node() {
    let fake = FakeConsul::start().await;
    let bad = Arc::new(FakeIssuer::new().failing("token refused"));
    let good = Arc::new(FakeIssuer::new());
    let status = AcmeStatus::new_shared();
    let a = AcmeService::new(
        Client::new(fake.url(), None),
        "wf/".into(),
        "node-a".into(),
        vec![NAME.into()],
        bad.clone(),
        timing(),
        status.clone(),
    );
    let b = service(&fake, "node-b", good.clone());

    let outcome = a.check_once().await;
    assert!(
        matches!(&outcome, CheckOutcome::Failed(e) if e.contains("token refused")),
        "{outcome:?}"
    );
    assert!(status.last_error().unwrap().contains("token refused"));
    let backoff: serde_json::Value =
        serde_json::from_slice(&fake.get("wf/acme/backoff").unwrap()).unwrap();
    assert_eq!(backoff["failures"], 1);
    assert_eq!(backoff["node"], "node-a");
    assert!(
        backoff["last_error"]
            .as_str()
            .unwrap()
            .contains("token refused")
    );

    assert_eq!(b.check_once().await, CheckOutcome::BackingOff);
    assert_eq!(bad.calls() + good.calls(), 1);
    assert!(fake.get("wf/tls/cert").is_none());
}

#[tokio::test]
async fn success_clears_backoff() {
    let fake = FakeConsul::start().await;
    let old =
        serde_json::json!({"failures": 3, "next_at_ms": 0, "last_error": "old", "node": "node-b"});
    put(&fake, "wf/acme/backoff", old.to_string().as_bytes()).await;
    let a = service(&fake, "node-a", Arc::new(FakeIssuer::new()));

    assert_eq!(a.check_once().await, CheckOutcome::Issued);
    assert!(fake.get("wf/acme/backoff").is_none());
}

#[tokio::test]
async fn not_due_does_nothing() {
    let fake = FakeConsul::start().await;
    let (fresh, _) = FakeIssuer::pair(&[NAME], -1, 89);
    put(&fake, "wf/tls/cert", fresh.as_bytes()).await;
    let issuer = Arc::new(FakeIssuer::new());
    let a = service(&fake, "node-a", issuer.clone());

    assert_eq!(a.check_once().await, CheckOutcome::NotDue);
    assert_eq!(issuer.calls(), 0);
    assert_eq!(fake.session_creates(), 0);
}

#[tokio::test]
async fn consul_error_retries_after_backoff_start() {
    let mut fake = FakeConsul::start().await;
    fake.stop();
    let status = AcmeStatus::new_shared();
    let a = AcmeService::new(
        Client::new(fake.url(), None),
        "wf/".into(),
        "node-a".into(),
        vec![NAME.into()],
        Arc::new(FakeIssuer::new()),
        timing(),
        status.clone(),
    );
    let before = std::time::SystemTime::now();
    assert!(matches!(a.check_once().await, CheckOutcome::Failed(_)));
    let retry = status
        .retry_at()
        .expect("a failed check schedules an early retry");
    let wait = retry.duration_since(before).unwrap();
    assert!(
        wait <= timing().backoff_start + Duration::from_secs(5),
        "{wait:?}"
    );
    assert!(wait >= timing().backoff_start, "{wait:?}");
}
