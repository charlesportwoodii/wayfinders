use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use arc_swap::ArcSwap;
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hickory_proto::op::{Message, Query, ResponseCode};
use hickory_proto::rr::{Name, RData, RecordType};
use wayfinder::config::node::TlsPaths;
use wayfinder::config::shared::{CacheConfig, SharedConfig};
use wayfinder::dns::{Engine, ForwardError, Forwarded, Forwarder, PoolId, Snapshot};
use wayfinder::http::server::{self, HttpServer};
use wayfinder::overrides::Overrides;
use wayfinder::tls::CertStore;
use wayfinder::{http, install_crypto_provider, zone};

const DNS_MESSAGE: &str = "application/dns-message";

struct NoUpstream;

#[async_trait]
impl Forwarder for NoUpstream {
    async fn forward(&self, _: &PoolId, _: &Query) -> Result<Forwarded, ForwardError> {
        Err(ForwardError::Failed("no upstream in this test".into()))
    }
}

fn engine() -> Arc<Engine> {
    let text = "$TTL 300\n\
        @ IN SOA ns1.example.test. admin.example.test. 1 3600 600 86400 60\n\
        @ IN NS ns1.example.test.\n\
        ns1 IN A 192.0.2.1\n\
        www IN A 192.0.2.10\n\
        mixed 30 IN A 192.0.2.20\n\
        mixed 120 IN A 192.0.2.21\n";
    let z = zone::parse("example.test.", text).unwrap();
    let snap = Snapshot {
        overrides: Overrides::default(),
        zones: [(z.origin.clone(), z)].into_iter().collect(),
        shared: SharedConfig {
            forwards: vec![],
            default_upstreams: vec![],
            cache: CacheConfig::default(),
        },
    };
    Arc::new(Engine::new(
        Arc::new(ArcSwap::from_pointee(snap)),
        Arc::new(NoUpstream),
    ))
}

struct TestDir(PathBuf);

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Fixture {
    _dir: TestDir,
    server: HttpServer,
    cert_der: Vec<u8>,
}

impl Fixture {
    fn addr(&self) -> SocketAddr {
        self.server.local_addr()
    }

    fn url(&self, path: &str) -> String {
        format!("https://localhost:{}{path}", self.addr().port())
    }

    fn client(&self, http2: bool) -> reqwest::Client {
        let cert = reqwest::Certificate::from_der(&self.cert_der).unwrap();
        let b = reqwest::Client::builder()
            .tls_certs_only([cert])
            .resolve("localhost", self.addr());
        if http2 {
            b.http2_prior_knowledge()
        } else {
            b.http1_only()
        }
        .build()
        .unwrap()
    }
}

async fn start() -> Fixture {
    install_crypto_provider();
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "wayfinder-doh-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = TestDir(dir);
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let paths = TlsPaths {
        cert: dir.0.join("tls.crt"),
        key: dir.0.join("tls.key"),
    };
    std::fs::write(&paths.cert, ck.cert.pem()).unwrap();
    std::fs::write(&paths.key, ck.signing_key.serialize_pem()).unwrap();
    let certs = CertStore::load(&paths).unwrap();
    let app = http::app(engine());
    let server = server::spawn((Ipv4Addr::LOCALHOST, 0).into(), app, certs)
        .await
        .unwrap();
    Fixture {
        _dir: dir,
        server,
        cert_der: ck.cert.der().to_vec(),
    }
}

fn wire(name: &str, t: RecordType) -> Vec<u8> {
    let mut m = Message::query();
    m.metadata.id = 0;
    m.metadata.recursion_desired = true;
    m.add_query(Query::query(Name::from_ascii(name).unwrap(), t));
    m.to_vec().unwrap()
}

fn is_dns_message(resp: &reqwest::Response) -> bool {
    resp.headers().get("content-type").map(|v| v.as_bytes()) == Some(DNS_MESSAGE.as_bytes())
}

#[tokio::test]
async fn doh_get_http1() {
    let f = start().await;
    let q = URL_SAFE_NO_PAD.encode(wire("www.example.test.", RecordType::A));
    let resp = f
        .client(false)
        .get(f.url(&format!("/dns-query?dns={q}")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.version(), reqwest::Version::HTTP_11);
    assert_eq!(resp.status(), 200);
    assert!(is_dns_message(&resp));
    let m = Message::from_vec(&resp.bytes().await.unwrap()).unwrap();
    assert_eq!(m.metadata.response_code, ResponseCode::NoError);
    assert!(m.metadata.authoritative);
    match &m.answers[0].data {
        RData::A(a) => assert_eq!(a.0, Ipv4Addr::new(192, 0, 2, 10)),
        other => panic!("expected A, got {other:?}"),
    }
}

#[tokio::test]
async fn doh_post_http2() {
    let f = start().await;
    let resp = f
        .client(true)
        .post(f.url("/dns-query"))
        .header("content-type", DNS_MESSAGE)
        .body(wire("www.example.test.", RecordType::A))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.version(), reqwest::Version::HTTP_2);
    assert_eq!(resp.status(), 200);
    assert!(is_dns_message(&resp));
    let m = Message::from_vec(&resp.bytes().await.unwrap()).unwrap();
    assert_eq!(m.answers.len(), 1);
}

#[tokio::test]
async fn doh_sets_cache_control_min_ttl() {
    let f = start().await;
    let q = URL_SAFE_NO_PAD.encode(wire("mixed.example.test.", RecordType::A));
    let resp = f
        .client(false)
        .get(f.url(&format!("/dns-query?dns={q}")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers().get("cache-control").unwrap(), "max-age=30");
}

#[tokio::test]
async fn doh_bad_base64_is_400() {
    let f = start().await;
    let resp = f
        .client(false)
        .get(f.url("/dns-query?dns=***not-base64***"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
}

#[tokio::test]
async fn doh_wrong_content_type_is_415() {
    let f = start().await;
    let resp = f
        .client(false)
        .post(f.url("/dns-query"))
        .header("content-type", "text/plain")
        .body(wire("www.example.test.", RecordType::A))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 415);
}

#[tokio::test]
async fn doh_garbage_wire_is_400() {
    let f = start().await;
    let resp = f
        .client(false)
        .post(f.url("/dns-query"))
        .header("content-type", DNS_MESSAGE)
        .body(vec![1u8, 2, 3])
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
}

#[tokio::test]
async fn doh_oversize_is_413() {
    let f = start().await;
    let resp = f
        .client(false)
        .post(f.url("/dns-query"))
        .header("content-type", DNS_MESSAGE)
        .body(vec![0u8; 65536])
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 413);
}

#[tokio::test]
async fn doh_no_question_is_formerr() {
    let f = start().await;
    let mut m = Message::query();
    m.metadata.id = 7;
    let resp = f
        .client(false)
        .post(f.url("/dns-query"))
        .header("content-type", DNS_MESSAGE)
        .body(m.to_vec().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let r = Message::from_vec(&resp.bytes().await.unwrap()).unwrap();
    assert_eq!(r.metadata.id, 7);
    assert_eq!(r.metadata.response_code, ResponseCode::FormErr);
}

#[tokio::test]
async fn healthz_ok() {
    let f = start().await;
    let resp = f.client(false).get(f.url("/healthz")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.text().await.unwrap(), "ok");
}

#[tokio::test]
async fn other_paths_404_until_ui() {
    let f = start().await;
    let resp = f.client(false).get(f.url("/")).send().await.unwrap();
    assert_eq!(resp.status(), 404);
}
