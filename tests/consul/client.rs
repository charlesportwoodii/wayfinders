use crate::support;

use std::time::{Duration, Instant};

use support::fake_consul::FakeConsul;
use url::Url;
use wayfinder::consul::{Client, SessionRequest, TxnOp};
use wayfinder::errors::ConsulError;

fn client(fake: &FakeConsul) -> Client {
    Client::new(fake.url(), None)
}

#[tokio::test]
async fn put_and_list() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    assert!(c.cas_put("wf/a", b"one", 0, 0).await.unwrap());
    assert!(c.cas_put("wf/b", b"two", 0, 0).await.unwrap());
    assert!(c.cas_put("other/c", b"three", 0, 0).await.unwrap());
    let list = c.list("wf/", None).await.unwrap();
    assert_eq!(list.entries.len(), 2);
    assert_eq!(list.entries[0].key, "wf/a");
    assert_eq!(list.entries[0].value, b"one");
    assert_eq!(list.entries[1].key, "wf/b");
    assert!(list.index >= list.entries[1].modify_index);
    c.delete("wf/a").await.unwrap();
    let list = c.list("wf/", None).await.unwrap();
    assert_eq!(list.entries.len(), 1);
    // Empty prefix is an empty list, not an error.
    let empty = c.list("nothing/", None).await.unwrap();
    assert!(empty.entries.is_empty());
    assert!(empty.index > 0);
}

#[tokio::test]
async fn cas_conflict_returns_false() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    assert!(c.cas_put("wf/a", b"one", 0, 0).await.unwrap());
    let idx = c.list("wf/", None).await.unwrap().entries[0].modify_index;
    assert!(!c.cas_put("wf/a", b"x", 0, idx + 100).await.unwrap());
    assert!(c.cas_put("wf/a", b"two", 0, idx).await.unwrap());
    // The old index is now stale.
    assert!(!c.cas_put("wf/a", b"three", 0, idx).await.unwrap());
    assert_eq!(c.list("wf/", None).await.unwrap().entries[0].value, b"two");
}

#[tokio::test]
async fn cas_zero_only_if_absent() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    assert!(c.cas_put("wf/a", b"one", 0, 0).await.unwrap());
    assert!(!c.cas_put("wf/a", b"two", 0, 0).await.unwrap());
    assert_eq!(c.list("wf/", None).await.unwrap().entries[0].value, b"one");
}

#[tokio::test]
async fn blocking_list_wakes_on_change() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    c.cas_put("wf/a", b"one", 0, 0).await.unwrap();
    let index = c.list("wf/", None).await.unwrap().index;
    let waiter = {
        let c = client(&fake);
        tokio::spawn(async move { c.list("wf/", Some((index, Duration::from_secs(30)))).await })
    };
    // Let the waiter reach the server.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!waiter.is_finished());
    let start = Instant::now();
    c.cas_put("wf/b", b"two", 0, 0).await.unwrap();
    let list = waiter.await.unwrap().unwrap();
    assert!(
        start.elapsed() < Duration::from_millis(100),
        "{:?}",
        start.elapsed()
    );
    assert!(list.index > index);
    assert_eq!(list.entries.len(), 2);
}

#[tokio::test]
async fn blocking_list_times_out_with_same_index() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    c.cas_put("wf/a", b"one", 0, 0).await.unwrap();
    let index = c.list("wf/", None).await.unwrap().index;
    let start = Instant::now();
    let list = c
        .list("wf/", Some((index, Duration::from_millis(300))))
        .await
        .unwrap();
    assert!(start.elapsed() >= Duration::from_millis(250));
    assert_eq!(list.index, index);
    assert_eq!(list.entries.len(), 1);
}

#[tokio::test]
async fn txn_is_atomic() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    c.cas_put("wf/a", b"one", 0, 0).await.unwrap();
    let ops = [
        TxnOp::Set {
            key: "wf/new".into(),
            value: b"n".to_vec(),
            flags: 0,
        },
        TxnOp::Cas {
            key: "wf/a".into(),
            value: b"x".to_vec(),
            flags: 0,
            index: 9999,
        },
        TxnOp::Delete { key: "wf/a".into() },
    ];
    assert!(!c.txn(&ops).await.unwrap());
    let list = c.list("wf/", None).await.unwrap();
    assert_eq!(list.entries.len(), 1);
    assert_eq!(list.entries[0].value, b"one");

    let idx = list.entries[0].modify_index;
    let ops = [
        TxnOp::Set {
            key: "wf/new".into(),
            value: b"n".to_vec(),
            flags: 3,
        },
        TxnOp::Cas {
            key: "wf/a".into(),
            value: b"two".to_vec(),
            flags: 0,
            index: idx,
        },
    ];
    assert!(c.txn(&ops).await.unwrap());
    let list = c.list("wf/", None).await.unwrap();
    assert_eq!(list.entries.len(), 2);
    let ops = [
        TxnOp::DeleteCas {
            key: "wf/a".into(),
            index: list.entries[0].modify_index,
        },
        TxnOp::Delete {
            key: "wf/new".into(),
        },
    ];
    assert!(c.txn(&ops).await.unwrap());
    assert!(c.list("wf/", None).await.unwrap().entries.is_empty());
    // DeleteCas with a stale index fails and applies nothing.
    c.cas_put("wf/z", b"z", 0, 0).await.unwrap();
    let ops = [TxnOp::DeleteCas {
        key: "wf/z".into(),
        index: 1,
    }];
    assert!(!c.txn(&ops).await.unwrap());
    assert_eq!(c.list("wf/", None).await.unwrap().entries.len(), 1);
}

#[tokio::test]
async fn flags_round_trip() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    c.cas_put("wf/a", b"one", 42, 0).await.unwrap();
    let ops = [TxnOp::Set {
        key: "wf/b".into(),
        value: vec![0, 255, 7],
        flags: 7,
    }];
    assert!(c.txn(&ops).await.unwrap());
    let list = c.list("wf/", None).await.unwrap();
    assert_eq!(list.entries[0].flags, 42);
    assert_eq!(list.entries[1].flags, 7);
    assert_eq!(list.entries[1].value, vec![0, 255, 7]);
}

#[tokio::test]
async fn token_header_sent() {
    let fake = FakeConsul::start().await;
    let c = Client::new(fake.url(), Some("secret-token".into()));
    c.cas_put("wf/a", b"one", 0, 0).await.unwrap();
    c.list("wf/", None).await.unwrap();
    c.txn(&[TxnOp::Delete { key: "wf/a".into() }])
        .await
        .unwrap();
    c.delete("wf/a").await.unwrap();
    let seen = fake.tokens_seen();
    assert_eq!(seen.len(), 4);
    assert!(seen.iter().all(|t| t.as_deref() == Some("secret-token")));
    // No token configured: no header.
    let c = client(&fake);
    c.list("wf/", None).await.unwrap();
    assert_eq!(fake.tokens_seen().last().unwrap(), &None);
}

#[tokio::test]
async fn restart_with_lower_index_keeps_data() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    for i in 0..5 {
        c.cas_put(&format!("wf/{i}"), b"v", 0, 0).await.unwrap();
    }
    let before = c.list("wf/", None).await.unwrap();
    fake.restart_with_lower_index();
    let after = c.list("wf/", None).await.unwrap();
    assert_eq!(after.entries.len(), 5);
    assert!(after.index < before.index);
}

#[tokio::test]
async fn stopped_fake_returns_error() {
    let mut fake = FakeConsul::start().await;
    let c = client(&fake);
    fake.stop();
    assert!(c.list("wf/", None).await.is_err());
}

#[tokio::test]
async fn bad_token_is_denied_not_conflict() {
    let fake = FakeConsul::start_requiring_token("good").await;
    let good = Client::new(fake.url(), Some("good".into()));
    let bad = Client::new(fake.url(), Some("bad".into()));
    let none = client(&fake);
    assert!(good.cas_put("wf/a", b"one", 0, 0).await.unwrap());
    let op = [TxnOp::Cas {
        key: "wf/a".into(),
        value: b"x".to_vec(),
        flags: 0,
        index: 0,
    }];
    for c in [&bad, &none] {
        assert!(matches!(
            c.list("wf/", None).await,
            Err(ConsulError::Denied(_))
        ));
        assert!(matches!(
            c.cas_put("wf/b", b"x", 0, 0).await,
            Err(ConsulError::Denied(_))
        ));
        assert!(matches!(
            c.delete("wf/a").await,
            Err(ConsulError::Denied(_))
        ));
        assert!(matches!(c.txn(&op).await, Err(ConsulError::Denied(_))));
    }
    // A real CAS conflict with a good token is still Ok(false).
    assert!(!good.txn(&op).await.unwrap());
    assert_eq!(good.list("wf/", None).await.unwrap().entries.len(), 1);
}

#[tokio::test]
async fn stale_cas_on_key_containing_acl_is_not_denied() {
    let fake = FakeConsul::start_requiring_token("good").await;
    let c = Client::new(fake.url(), Some("good".into()));
    assert!(c.cas_put("wf/oracle", b"one", 0, 0).await.unwrap());
    let op = [TxnOp::Cas {
        key: "wf/oracle".into(),
        value: b"x".to_vec(),
        flags: 0,
        index: 1,
    }];
    assert!(!c.txn(&op).await.unwrap());
}

#[tokio::test]
async fn txn_over_64_ops_is_rejected() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    let op = |i: usize| TxnOp::Set {
        key: format!("wf/{i}"),
        value: vec![],
        flags: 0,
    };
    let ok: Vec<_> = (0..64).map(op).collect();
    assert!(c.txn(&ok).await.unwrap());
    let too_many: Vec<_> = (0..65).map(op).collect();
    assert!(matches!(
        c.txn(&too_many).await,
        Err(ConsulError::Status(413))
    ));
    assert_eq!(c.list("wf/", None).await.unwrap().entries.len(), 64);
}

#[tokio::test]
async fn empty_value_is_null_on_the_wire() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    assert!(c.cas_put("wf/e", b"", 0, 0).await.unwrap());
    let raw = reqwest::Client::new()
        .get(format!("{}v1/kv/wf/e", fake.url()))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(raw.contains("\"Value\":null"), "{raw}");
    let list = c.list("wf/", None).await.unwrap();
    assert_eq!(list.entries[0].value, Vec::<u8>::new());
}

#[tokio::test]
async fn real_consul_smoke() {
    let Ok(bin) = std::env::var("WAYFINDER_CONSUL_BIN") else {
        eprintln!("skip real_consul_smoke: WAYFINDER_CONSUL_BIN not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("wf-consul-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut child = std::process::Command::new(bin)
        .args([
            "agent",
            "-dev",
            "-http-port=18500",
            "-bind=127.0.0.1",
            "-data-dir",
        ])
        .arg(&dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let c = Client::new(Url::parse("http://127.0.0.1:18500").unwrap(), None);
    let mut ready = false;
    for _ in 0..100 {
        if c.list("wf/", None).await.is_ok() {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let result = async {
        assert!(ready, "consul did not start");
        assert!(c.cas_put("wf/a", b"one", 5, 0).await.unwrap());
        assert!(!c.cas_put("wf/a", b"two", 0, 0).await.unwrap());
        let list = c.list("wf/", None).await.unwrap();
        assert_eq!(list.entries[0].flags, 5);
        let idx = list.index;
        let w = {
            let c = c.clone();
            tokio::spawn(async move { c.list("wf/", Some((idx, Duration::from_secs(10)))).await })
        };
        tokio::time::sleep(Duration::from_millis(200)).await;
        c.cas_put("wf/b", b"x", 0, 0).await.unwrap();
        assert!(w.await.unwrap().unwrap().index > idx);
        assert!(
            c.txn(&[TxnOp::Delete { key: "wf/b".into() }])
                .await
                .unwrap()
        );
    }
    .await;
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn lock_session() -> SessionRequest {
    SessionRequest::new(
        "wayfinder-acme".into(),
        Duration::from_secs(60),
        Duration::from_secs(15),
    )
}

#[tokio::test]
async fn acquire_is_exclusive() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    let a = c.session_create(&lock_session()).await.unwrap();
    let b = c.session_create(&lock_session()).await.unwrap();
    assert_ne!(a, b);
    assert!(c.acquire("wf/acme/lock", b"node-a", &a).await.unwrap());
    assert!(!c.acquire("wf/acme/lock", b"node-b", &b).await.unwrap());
    let held = c.get("wf/acme/lock").await.unwrap().unwrap();
    assert_eq!(held.value, b"node-a");
    assert_eq!(fake.session_creates(), 2);
}

#[tokio::test]
async fn session_expires_after_ttl_without_renew() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    let short = SessionRequest::new("short".into(), Duration::from_secs(1), Duration::ZERO);
    let a = c.session_create(&short).await.unwrap();
    assert!(c.acquire("wf/acme/lock", b"node-a", &a).await.unwrap());
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(!c.session_renew(&a).await.unwrap());
    let b = c.session_create(&lock_session()).await.unwrap();
    assert!(c.acquire("wf/acme/lock", b"node-b", &b).await.unwrap());
}

#[tokio::test]
async fn release_lets_another_acquire() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    let a = c.session_create(&lock_session()).await.unwrap();
    let b = c.session_create(&lock_session()).await.unwrap();
    assert!(c.acquire("wf/acme/lock", b"node-a", &a).await.unwrap());
    assert!(!c.release("wf/acme/lock", &b).await.unwrap());
    assert!(c.release("wf/acme/lock", &a).await.unwrap());
    assert!(c.acquire("wf/acme/lock", b"node-b", &b).await.unwrap());
}

#[tokio::test]
async fn expired_session_releases_lock() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    let a = c.session_create(&lock_session()).await.unwrap();
    assert!(c.acquire("wf/acme/lock", b"node-a", &a).await.unwrap());
    let before = c.list("wf/", None).await.unwrap().index;
    fake.expire_sessions();
    assert!(c.list("wf/", None).await.unwrap().index > before);
    let b = c.session_create(&lock_session()).await.unwrap();
    assert!(c.acquire("wf/acme/lock", b"node-b", &b).await.unwrap());
    assert!(c.acquire("wf/acme/other", b"x", &a).await.is_err());
}

#[tokio::test]
async fn renew_of_gone_session_is_false() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    let a = c.session_create(&lock_session()).await.unwrap();
    assert!(c.session_renew(&a).await.unwrap());
    c.session_destroy(&a).await.unwrap();
    assert!(!c.session_renew(&a).await.unwrap());
    let b = c.session_create(&lock_session()).await.unwrap();
    fake.expire_sessions();
    assert!(!c.session_renew(&b).await.unwrap());
}

#[tokio::test]
async fn txn_check_session_fails_for_non_holder() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    let a = c.session_create(&lock_session()).await.unwrap();
    let b = c.session_create(&lock_session()).await.unwrap();
    assert!(c.acquire("wf/acme/lock", b"node-a", &a).await.unwrap());
    let write = |session: &str| {
        vec![
            TxnOp::CheckSession {
                key: "wf/acme/lock".into(),
                session: session.to_owned(),
            },
            TxnOp::Set {
                key: "wf/tls/cert".into(),
                value: b"cert".to_vec(),
                flags: 0,
            },
        ]
    };
    assert!(!c.txn(&write(&b)).await.unwrap());
    assert!(c.get("wf/tls/cert").await.unwrap().is_none());
    assert!(c.txn(&write(&a)).await.unwrap());
    assert_eq!(c.get("wf/tls/cert").await.unwrap().unwrap().value, b"cert");
    fake.expire_sessions();
    assert!(!c.txn(&write(&a)).await.unwrap());
}

#[tokio::test]
async fn get_returns_exact_key_only() {
    let fake = FakeConsul::start().await;
    let c = client(&fake);
    assert!(c.cas_put("wf/a", b"one", 0, 0).await.unwrap());
    assert!(c.cas_put("wf/ab", b"two", 0, 0).await.unwrap());
    let a = c.get("wf/a").await.unwrap().unwrap();
    assert_eq!(a.key, "wf/a");
    assert_eq!(a.value, b"one");
    assert!(c.get("wf/missing").await.unwrap().is_none());
    assert_eq!(fake.get("wf/ab"), Some(b"two".to_vec()));
    assert_eq!(fake.get("wf/missing"), None);
}
