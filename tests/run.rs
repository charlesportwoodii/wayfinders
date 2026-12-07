mod support;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hickory_proto::op::{Message, Query, ResponseCode};
use hickory_proto::rr::rdata::A;
use hickory_proto::rr::{Name, RData, Record, RecordType};
use support::fake_consul::FakeConsul;
use support::fake_dns::FakeDns;
use tokio::net::UdpSocket;
use wayfinder::config::SharedConfig;
use wayfinder::config::node::{
    AuthConfig, ConsulConfig, ListenerConfig, ListenerKind, LogConfig, NodeConfig, TlsPaths,
};
use wayfinder::dns::snapshot::Snapshot;
use wayfinder::http::ui::auth::hash_password;
use wayfinder::overrides::Overrides;
use wayfinder::run::{self, Running};
use wayfinder::store::LocalCopy;

const OVERRIDES: &str = "192.0.2.9 box.example.test\n";

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> TestDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "wayfinder-run-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TestDir(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A node config on ephemeral loopback ports, with real cert files.
fn node(dir: &TestDir, consul: url::Url, https: bool) -> NodeConfig {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let tls = TlsPaths {
        cert: dir.0.join("tls.crt"),
        key: dir.0.join("tls.key"),
    };
    std::fs::write(&tls.cert, ck.cert.pem()).unwrap();
    std::fs::write(&tls.key, ck.signing_key.serialize_pem()).unwrap();
    let mut kinds = vec![ListenerKind::Udp, ListenerKind::Tcp];
    if https {
        kinds.push(ListenerKind::Https);
    }
    NodeConfig {
        node_name: "node-a.example.test".into(),
        listeners: kinds
            .into_iter()
            .map(|kind| ListenerConfig {
                addr: (Ipv4Addr::LOCALHOST, 0).into(),
                kind,
            })
            .collect(),
        tls,
        auth: AuthConfig {
            username: "admin".into(),
            password_hash: hash_password("correct horse battery staple").unwrap(),
        },
        consul: ConsulConfig {
            address: consul,
            token: None,
            prefix: "wf/".into(),
        },
        data_dir: dir.0.join("data"),
        log: LogConfig {
            level: "info".into(),
            query_log: false,
        },
    }
}

fn addr_of(running: &Running, kind: ListenerKind) -> SocketAddr {
    running
        .local_addrs()
        .into_iter()
        .find(|(k, _)| *k == kind)
        .unwrap()
        .1
}

async fn ask(server: SocketAddr, name: &str, t: RecordType) -> Message {
    let mut m = Message::query();
    m.metadata.id = 1;
    m.metadata.recursion_desired = true;
    m.add_query(Query::query(Name::from_ascii(name).unwrap(), t));
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    sock.send_to(&m.to_vec().unwrap(), server).await.unwrap();
    let mut buf = vec![0u8; 4096];
    let (n, _) = tokio::time::timeout(Duration::from_secs(3), sock.recv_from(&mut buf))
        .await
        .expect("no DNS reply")
        .unwrap();
    Message::from_vec(&buf[..n]).unwrap()
}

fn first_a(m: &Message) -> Option<Ipv4Addr> {
    m.answers.iter().find_map(|r| match &r.data {
        RData::A(a) => Some(a.0),
        _ => None,
    })
}

#[tokio::test]
async fn starts_with_consul_down_and_answers_from_local_copy() {
    let dir = TestDir::new();
    let saved = Snapshot {
        overrides: Overrides::parse(OVERRIDES).unwrap(),
        zones: Default::default(),
        shared: SharedConfig::parse("").unwrap(),
    };
    LocalCopy::new(dir.0.join("data")).save(&saved).unwrap();

    let mut fake = FakeConsul::start().await;
    let url = fake.url();
    fake.stop();

    wayfinder::install_crypto_provider();
    let running = run::start(node(&dir, url, true)).await.unwrap();
    let reply = ask(
        addr_of(&running, ListenerKind::Udp),
        "box.example.test.",
        RecordType::A,
    )
    .await;
    assert_eq!(reply.metadata.response_code, ResponseCode::NoError);
    assert_eq!(first_a(&reply), Some(Ipv4Addr::new(192, 0, 2, 9)));

    // The listeners the node runs are all reported with their bound ports.
    let kinds: Vec<ListenerKind> = running.local_addrs().into_iter().map(|(k, _)| k).collect();
    assert_eq!(
        kinds,
        [ListenerKind::Udp, ListenerKind::Tcp, ListenerKind::Https]
    );
    assert!(
        running
            .local_addrs()
            .iter()
            .all(|(_, a)| a.port() != 0 && a.ip().is_loopback())
    );
    running.shutdown().await;
}

#[tokio::test]
async fn starts_with_empty_data_dir_and_consul_up() {
    let dir = TestDir::new();
    let fake = FakeConsul::start().await;
    let client = wayfinder::consul::Client::new(fake.url(), None);
    assert!(
        client
            .cas_put("wf/overrides", OVERRIDES.as_bytes(), 0, 0)
            .await
            .unwrap()
    );

    wayfinder::install_crypto_provider();
    let running = run::start(node(&dir, fake.url(), false)).await.unwrap();
    // No `https` listener was asked for, so none is started.
    assert_eq!(running.local_addrs().len(), 2);
    let udp = addr_of(&running, ListenerKind::Udp);

    let start = Instant::now();
    loop {
        let reply = ask(udp, "box.example.test.", RecordType::A).await;
        if first_a(&reply) == Some(Ipv4Addr::new(192, 0, 2, 9)) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "data from Consul never reached DNS"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // The synced data is also saved to the data dir.
    assert!(dir.0.join("data").join("overrides").is_file());
    running.shutdown().await;
}

#[tokio::test]
async fn a_bad_password_hash_stops_startup() {
    let dir = TestDir::new();
    let mut fake = FakeConsul::start().await;
    let url = fake.url();
    fake.stop();
    let mut cfg = node(&dir, url, true);
    cfg.auth.password_hash = "not-a-hash".into();
    wayfinder::install_crypto_provider();
    let err = run::start(cfg).await.err().expect("startup must fail");
    assert!(err.to_string().contains("password"), "{err}");
}

fn a_record(name: &str, ip: Ipv4Addr) -> (Name, RecordType, Vec<Record>) {
    let n = Name::from_ascii(name).unwrap();
    (
        n.clone(),
        RecordType::A,
        vec![Record::from_rdata(n, 60, RData::A(A(ip)))],
    )
}

#[tokio::test]
async fn compare_reports_difference_and_exit_code() {
    let a = FakeDns::start(vec![
        a_record("same.example.test.", Ipv4Addr::new(192, 0, 2, 1)),
        a_record("diff.example.test.", Ipv4Addr::new(192, 0, 2, 2)),
    ])
    .await;
    let b = FakeDns::start(vec![
        a_record("same.example.test.", Ipv4Addr::new(192, 0, 2, 1)),
        a_record("diff.example.test.", Ipv4Addr::new(192, 0, 2, 3)),
    ])
    .await;

    let dir = TestDir::new();
    let names = dir.0.join("names.txt");
    std::fs::write(
        &names,
        "# a comment\nsame.example.test\n\ndiff.example.test.\n",
    )
    .unwrap();
    let only_same = dir.0.join("same.txt");
    std::fs::write(&only_same, "same.example.test\n").unwrap();

    // Library: one difference, for the right name and type.
    let list = wayfinder::compare::read_names(&names).unwrap();
    assert_eq!(list, ["same.example.test.", "diff.example.test."]);
    let report = wayfinder::compare::compare(a.addr(), b.addr(), &list).await;
    assert!(report.failures.is_empty(), "{report:?}");
    let diffs = report.diffs;
    assert_eq!(diffs.len(), 1, "{diffs:?}");
    assert_eq!(diffs[0].name, "diff.example.test.");
    assert_eq!(diffs[0].rtype, RecordType::A);
    assert!(diffs[0].a.iter().any(|l| l.contains("192.0.2.2")));
    assert!(diffs[0].b.iter().any(|l| l.contains("192.0.2.3")));

    // Binary: exit 1 and the difference on stdout; exit 0 and nothing when equal.
    let exe = env!("CARGO_BIN_EXE_wayfinder");
    let run_cli = |file: PathBuf, a: SocketAddr, b: SocketAddr| {
        tokio::task::spawn_blocking(move || {
            std::process::Command::new(exe)
                .args([
                    "compare",
                    "--a",
                    &a.to_string(),
                    "--b",
                    &b.to_string(),
                    "--names",
                ])
                .arg(file)
                .output()
                .unwrap()
        })
    };
    let out = run_cli(names, a.addr(), b.addr()).await.unwrap();
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("diff.example.test."), "{text}");
    assert!(!text.contains("same.example.test."), "{text}");

    let out = run_cli(only_same, a.addr(), b.addr()).await.unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
}

/// An address nothing listens on: a UDP port that was bound and then closed.
fn closed_udp_port() -> SocketAddr {
    std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
}

#[tokio::test]
async fn compare_fails_when_both_servers_are_down() {
    let (a, b) = (closed_udp_port(), closed_udp_port());
    let report = wayfinder::compare::compare(a, b, &["x.example.test.".to_string()]).await;
    assert!(
        report.diffs.is_empty(),
        "equal errors must not look like equal answers"
    );
    assert!(!report.is_clean());
    assert_eq!(
        report.failures.len(),
        10,
        "5 types on 2 servers: {report:?}"
    );

    let dir = TestDir::new();
    let names = dir.0.join("names.txt");
    std::fs::write(
        &names,
        "x.example.test
",
    )
    .unwrap();
    let exe = env!("CARGO_BIN_EXE_wayfinder");
    let out = tokio::task::spawn_blocking(move || {
        std::process::Command::new(exe)
            .args([
                "compare",
                "--a",
                &a.to_string(),
                "--b",
                &b.to_string(),
                "--names",
            ])
            .arg(names)
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert_eq!(out.status.code(), Some(1));
}

#[tokio::test]
async fn syncer_keeps_applying_after_https_stops() {
    let dir = TestDir::new();
    let fake = FakeConsul::start().await;
    wayfinder::install_crypto_provider();
    let running = run::start(node(&dir, fake.url(), true)).await.unwrap();
    running.stop_https();
    tokio::time::sleep(Duration::from_millis(300)).await;

    let client = wayfinder::consul::Client::new(fake.url(), None);
    assert!(
        client
            .cas_put("wf/overrides", OVERRIDES.as_bytes(), 0, 0)
            .await
            .unwrap()
    );
    let udp = addr_of(&running, ListenerKind::Udp);
    let start = Instant::now();
    loop {
        let reply = ask(udp, "box.example.test.", RecordType::A).await;
        if first_a(&reply) == Some(Ipv4Addr::new(192, 0, 2, 9)) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the syncer stopped with the HTTPS server"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    running.shutdown().await;
}

#[tokio::test]
async fn a_dead_dns_listener_is_fatal() {
    let dir = TestDir::new();
    let fake = FakeConsul::start().await;
    wayfinder::install_crypto_provider();
    let mut running = run::start(node(&dir, fake.url(), true)).await.unwrap();
    // Nothing is fatal while all listeners run.
    assert!(
        tokio::time::timeout(Duration::from_millis(300), running.fatal())
            .await
            .is_err()
    );
    running.kill_dns_listener(1);
    let msg = tokio::time::timeout(Duration::from_secs(3), running.fatal())
        .await
        .expect("a dead listener must be reported");
    assert!(msg.contains("Tcp"), "{msg}");
    running.shutdown().await;
}

#[tokio::test]
async fn a_dead_https_server_is_fatal() {
    let dir = TestDir::new();
    let fake = FakeConsul::start().await;
    wayfinder::install_crypto_provider();
    let mut running = run::start(node(&dir, fake.url(), true)).await.unwrap();
    running.stop_https();
    let msg = tokio::time::timeout(Duration::from_secs(3), running.fatal())
        .await
        .expect("a dead HTTPS server must be reported");
    assert!(msg.contains("HTTPS"), "{msg}");
    running.shutdown().await;
}

#[tokio::test]
async fn expired_tombstones_are_pruned_by_the_daily_task() {
    let fake = FakeConsul::start().await;
    let client = wayfinder::consul::Client::new(fake.url(), None);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let day = 86_400_000u64;
    for (name, age) in [("old.test", 31), ("new.test", 29)] {
        let ms = (now_ms - age * day).to_string();
        assert!(
            client
                .cas_put(&format!("wf/deleted/{name}"), ms.as_bytes(), 0, 0)
                .await
                .unwrap()
        );
    }
    let writer = wayfinder::store::write::Writer::new(client.clone(), "wf/".into());
    let task = tokio::spawn(run::prune_loop(
        writer,
        Duration::from_millis(50),
        Duration::from_secs(86_400),
    ));
    let start = Instant::now();
    loop {
        let list = client.list("wf/deleted/", None).await.unwrap();
        let keys: Vec<&str> = list.entries.iter().map(|e| e.key.as_str()).collect();
        if keys == ["wf/deleted/new.test"] {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "not pruned: {keys:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    task.abort();
}
