use crate::support;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hickory_proto::op::{Message, Query, ResponseCode};
use hickory_proto::rr::{Name, RData, RecordType};
use rustls::pki_types::pem::PemObject;
use support::fake_consul::FakeConsul;
use tokio::net::UdpSocket;
use wayfinder::config::SharedConfig;
use wayfinder::config::{
    AuthConfig, ConsulConfig, ListenerConfig, ListenerKind, LogConfig, NodeConfig,
};
use wayfinder::dns::Snapshot;
use wayfinder::http::ui::Password;
use wayfinder::overrides::Overrides;
use wayfinder::run::{NodeRuntime, Running, TombstonePruner};
use wayfinder::store::{LocalCopy, TlsCopy};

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

/// A node config on ephemeral loopback ports, with a local TLS copy in its data dir.
fn node(dir: &TestDir, consul: url::Url, https: bool) -> NodeConfig {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    TlsCopy::new(&dir.0.join("data"))
        .save(
            ck.cert.pem().as_bytes(),
            ck.signing_key.serialize_pem().as_bytes(),
        )
        .unwrap();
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
        acme: None,
        auth: AuthConfig {
            username: "admin".into(),
            password_hash: Password::hash("correct horse battery staple").unwrap(),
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

    wayfinder::tls::RingProvider::install();
    let running = NodeRuntime::start(node(&dir, url, true)).await.unwrap();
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

    wayfinder::tls::RingProvider::install();
    let running = NodeRuntime::start(node(&dir, fake.url(), false))
        .await
        .unwrap();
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
    wayfinder::tls::RingProvider::install();
    let err = NodeRuntime::start(cfg)
        .await
        .err()
        .expect("startup must fail");
    assert!(err.to_string().contains("password"), "{err}");
}

#[tokio::test]
async fn syncer_keeps_applying_after_https_stops() {
    let dir = TestDir::new();
    let fake = FakeConsul::start().await;
    wayfinder::tls::RingProvider::install();
    let running = NodeRuntime::start(node(&dir, fake.url(), true))
        .await
        .unwrap();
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
    wayfinder::tls::RingProvider::install();
    let mut running = NodeRuntime::start(node(&dir, fake.url(), true))
        .await
        .unwrap();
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
    wayfinder::tls::RingProvider::install();
    let mut running = NodeRuntime::start(node(&dir, fake.url(), true))
        .await
        .unwrap();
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
    let writer = wayfinder::store::Writer::new(client.clone(), "wf/".into());
    let task = tokio::spawn(TombstonePruner::run(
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

#[tokio::test]
async fn serves_https_from_local_tls_copy() {
    let dir = TestDir::new();
    let mut fake = FakeConsul::start().await;
    fake.stop();
    wayfinder::tls::RingProvider::install();
    let cfg = node(&dir, fake.url(), true);
    let (cert, _) = TlsCopy::new(&cfg.data_dir).load().unwrap().unwrap();
    let der = rustls::pki_types::CertificateDer::from_pem_slice(&cert).unwrap();
    let running = NodeRuntime::start(cfg).await.unwrap();

    let mut roots = rustls::RootCertStore::empty();
    roots.add(der.clone()).unwrap();
    let client = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect(addr_of(&running, ListenerKind::Https))
        .await
        .unwrap();
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let tls = tokio_rustls::TlsConnector::from(std::sync::Arc::new(client))
        .connect(name, tcp)
        .await
        .unwrap();
    assert_eq!(tls.get_ref().1.peer_certificates().unwrap()[0], der);
    running.shutdown().await;
}

/// A node config with no local TLS copy.
fn node_without_tls(dir: &TestDir, consul: url::Url, https: bool) -> NodeConfig {
    let cfg = node(dir, consul, https);
    std::fs::remove_dir_all(cfg.data_dir.join("tls")).unwrap();
    cfg
}

/// The leaf the HTTPS listener presents, trusting only `roots`; `Err` when the handshake fails.
async fn https_leaf(
    running: &Running,
    roots: &[&rustls::pki_types::CertificateDer<'static>],
) -> std::io::Result<rustls::pki_types::CertificateDer<'static>> {
    let mut store = rustls::RootCertStore::empty();
    for r in roots {
        store.add((*r).clone()).unwrap();
    }
    let client = rustls::ClientConfig::builder()
        .with_root_certificates(store)
        .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect(addr_of(running, ListenerKind::Https)).await?;
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let tls = tokio_rustls::TlsConnector::from(std::sync::Arc::new(client))
        .connect(name, tcp)
        .await?;
    Ok(tls.get_ref().1.peer_certificates().unwrap()[0].clone())
}

#[tokio::test]
async fn pair_in_consul_reaches_https_without_restart() {
    let dir = TestDir::new();
    let fake = FakeConsul::start().await;
    wayfinder::tls::RingProvider::install();
    let cfg = node_without_tls(&dir, fake.url(), true);
    let data_dir = cfg.data_dir.clone();
    let running = NodeRuntime::start(cfg).await.unwrap();

    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let der = ck.cert.der().clone();
    assert!(https_leaf(&running, &[&der]).await.is_err());

    let c = wayfinder::consul::Client::new(fake.url(), None);
    let cert = ck.cert.pem();
    let key = ck.signing_key.serialize_pem();
    assert!(c.cas_put("wf/tls/key", key.as_bytes(), 0, 0).await.unwrap());
    assert!(
        c.cas_put("wf/tls/cert", cert.as_bytes(), 0, 0)
            .await
            .unwrap()
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(leaf) = https_leaf(&running, &[&der]).await {
            assert_eq!(leaf, der);
            break;
        }
        assert!(Instant::now() < deadline, "pair from consul not served");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let saved = TlsCopy::new(&data_dir).load().unwrap().unwrap();
    assert_eq!(saved, (cert.into_bytes(), key.into_bytes()));
    running.shutdown().await;
}

#[tokio::test]
async fn bad_pair_in_consul_keeps_old_pair() {
    let dir = TestDir::new();
    let fake = FakeConsul::start().await;
    wayfinder::tls::RingProvider::install();
    let cfg = node(&dir, fake.url(), true);
    let data_dir = cfg.data_dir.clone();
    let (cert_a, key_a) = TlsCopy::new(&data_dir).load().unwrap().unwrap();
    let der_a = rustls::pki_types::CertificateDer::from_pem_slice(&cert_a).unwrap();
    let running = NodeRuntime::start(cfg).await.unwrap();
    assert_eq!(https_leaf(&running, &[&der_a]).await.unwrap(), der_a);

    // Cert B with key A
    let b = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let c = wayfinder::consul::Client::new(fake.url(), None);
    assert!(c.cas_put("wf/tls/key", &key_a, 0, 0).await.unwrap());
    assert!(
        c.cas_put("wf/tls/cert", b.cert.pem().as_bytes(), 0, 0)
            .await
            .unwrap()
    );
    tokio::time::sleep(Duration::from_secs(1)).await;

    let der_b = b.cert.der().clone();
    assert_eq!(
        https_leaf(&running, &[&der_a, &der_b]).await.unwrap(),
        der_a
    );
    assert_eq!(
        TlsCopy::new(&data_dir).load().unwrap().unwrap(),
        (cert_a, key_a)
    );
    running.shutdown().await;
}

#[tokio::test]
async fn consul_down_without_tls_serves_plain_dns() {
    let dir = TestDir::new();
    let mut fake = FakeConsul::start().await;
    let url = fake.url();
    fake.stop();
    wayfinder::tls::RingProvider::install();
    let mut running = NodeRuntime::start(node_without_tls(&dir, url, true))
        .await
        .unwrap();
    let reply = ask(
        addr_of(&running, ListenerKind::Udp),
        "box.example.test.",
        RecordType::A,
    )
    .await;
    assert_eq!(reply.metadata.id, 1);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), running.fatal())
            .await
            .is_err(),
        "the node must keep running"
    );
    running.shutdown().await;
}
