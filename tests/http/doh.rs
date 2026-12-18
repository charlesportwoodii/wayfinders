use crate::support;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use arc_swap::ArcSwap;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hickory_proto::op::{Edns, Message, Query, ResponseCode};
use hickory_proto::rr::{Name, RData, RecordType};
use support::no_upstream::NoUpstream;
use support::test_dir::TestDir;
use wayfinder::config::{CacheConfig, SharedConfig};
use wayfinder::dns::{Engine, Snapshot};
use wayfinder::http::{HttpApp, HttpServer};
use wayfinder::overrides::Overrides;
use wayfinder::tls::CertStore;
use wayfinder::tls::RingProvider;
use wayfinder::zone::Zone;

const DNS_MESSAGE: &str = "application/dns-message";

fn engine() -> Arc<Engine> {
    let text = "$TTL 300\n\
        @ IN SOA ns1.example.test. admin.example.test. 1 3600 600 86400 60\n\
        @ IN NS ns1.example.test.\n\
        ns1 IN A 192.0.2.1\n\
        www IN A 192.0.2.10\n\
        mixed 30 IN A 192.0.2.20\n\
        mixed 120 IN A 192.0.2.21\n";
    let z = Zone::parse("example.test.", text).unwrap();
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

struct Fixture {
    _dir: TestDir,
    server: HttpServer,
    cert_der: Vec<u8>,
    metrics: Arc<wayfinder::metrics::MetricsRegistry>,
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
    RingProvider::install();
    let dir = TestDir::new();
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let certs = CertStore::empty();
    certs
        .install_pem(
            ck.cert.pem().as_bytes(),
            ck.signing_key.serialize_pem().as_bytes(),
        )
        .unwrap();
    let metrics = wayfinder::metrics::MetricsRegistry::new_shared();
    let app = HttpApp::router(engine(), metrics.clone());
    let server = HttpServer::spawn((Ipv4Addr::LOCALHOST, 0).into(), app, certs)
        .await
        .unwrap();
    Fixture {
        _dir: dir,
        server,
        cert_der: ck.cert.der().to_vec(),
        metrics,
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

#[tokio::test]
async fn doh_echoes_edns_opt() {
    let f = start().await;
    let mut m = Message::query();
    m.metadata.id = 0;
    m.metadata.recursion_desired = true;
    m.add_query(Query::query(
        Name::from_ascii("www.example.test.").unwrap(),
        RecordType::A,
    ));
    let mut edns = Edns::new();
    edns.set_max_payload(4096);
    m.set_edns(edns);

    let post = |body: Vec<u8>| {
        f.client(true)
            .post(f.url("/dns-query"))
            .header("content-type", DNS_MESSAGE)
            .body(body)
            .send()
    };
    let with = post(m.to_vec().unwrap()).await.unwrap();
    let with = Message::from_vec(&with.bytes().await.unwrap()).unwrap();
    let opt = with.edns.expect("the reply carries an OPT record");
    assert_eq!(opt.version(), 0);
    assert_eq!(opt.max_payload(), 1232);

    let without = post(wire("www.example.test.", RecordType::A))
        .await
        .unwrap();
    let without = Message::from_vec(&without.bytes().await.unwrap()).unwrap();
    assert!(without.edns.is_none());
}

#[tokio::test]
async fn doh_queries_and_bad_bytes_are_counted_on_doh_listener() {
    let f = start().await;
    let resp = f
        .client(true)
        .post(f.url("/dns-query"))
        .header("content-type", DNS_MESSAGE)
        .body(wire("www.example.test.", RecordType::A))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let resp = f
        .client(true)
        .post(f.url("/dns-query"))
        .header("content-type", DNS_MESSAGE)
        .body(vec![1u8, 2, 3])
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    let s = f.metrics.snapshot();
    assert_eq!(
        s.value(
            "dns_queries_total",
            &[("listener", "doh"), ("step", "zone"), ("rcode", "NOERROR")]
        ),
        Some(1.0)
    );
    assert_eq!(
        s.value(
            "dns_dropped_total",
            &[("listener", "doh"), ("reason", "formerr")]
        ),
        Some(1.0)
    );
}
