use crate::support;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use futures_util::StreamExt;
use hickory_proto::op::{Edns, Message, Query, ResponseCode};
use hickory_proto::rr::{Name, RData, RecordType};
use hickory_server::net::h3::H3ClientStream;
use hickory_server::net::quic::QuicClientStream;
use hickory_server::net::xfer::DnsRequestSender;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use support::no_upstream::NoUpstream;
use support::pem::Pem;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio_rustls::TlsConnector;
use wayfinder::config::{CacheConfig, SharedConfig};
use wayfinder::config::{ListenerConfig, ListenerKind};
use wayfinder::dns::DnsServer;
use wayfinder::dns::{Engine, Snapshot};
use wayfinder::overrides::Overrides;
use wayfinder::tls::{CertStore, RingProvider};
use wayfinder::zone::Zone;

const DEADLINE: Duration = Duration::from_secs(10);

fn n(s: &str) -> Name {
    Name::from_ascii(s).unwrap()
}

fn zone_text() -> String {
    let mut z = String::from(
        "$TTL 300\n\
         @ IN SOA ns1.example.test. admin.example.test. 1 3600 600 86400 60\n\
         @ IN NS ns1.example.test.\n\
         ns1 IN A 192.0.2.1\n\
         www IN A 192.0.2.10\n",
    );
    for i in 0..60 {
        z.push_str(&format!(
            "big IN TXT \"chunk-{i:02}-0123456789012345678901234567\"\n"
        ));
    }
    z
}

fn engine() -> Arc<Engine> {
    let z = Zone::parse("example.test.", &zone_text()).unwrap();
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

fn gen_cert() -> Pem {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    Pem {
        cert: ck.cert.pem(),
        key: ck.signing_key.serialize_pem(),
        der: ck.cert.der().clone(),
    }
}

struct Fixture {
    store: Arc<CertStore>,
    server: DnsServer,
}

impl Fixture {
    fn addr(&self, kind: ListenerKind) -> SocketAddr {
        self.server
            .local_addrs()
            .into_iter()
            .find(|(k, _)| *k == kind)
            .unwrap()
            .1
    }
}

fn install(store: &CertStore, pem: &Pem) {
    store
        .install_pem(pem.cert.as_bytes(), pem.key.as_bytes())
        .unwrap();
}

async fn start(first: &Pem, kinds: &[ListenerKind]) -> Fixture {
    let fx = start_empty(kinds).await;
    install(&fx.store, first);
    fx
}

async fn start_empty(kinds: &[ListenerKind]) -> Fixture {
    RingProvider::install();
    let store = CertStore::empty();
    let listeners: Vec<ListenerConfig> = kinds
        .iter()
        .map(|k| ListenerConfig {
            addr: (Ipv4Addr::LOCALHOST, 0).into(),
            kind: *k,
        })
        .collect();
    let server = DnsServer::spawn(engine(), &listeners, store.clone())
        .await
        .unwrap();
    Fixture { store, server }
}

fn client_config(trusted: &[&Pem]) -> ClientConfig {
    let mut roots = RootCertStore::empty();
    for p in trusted {
        roots.add(p.der.clone()).unwrap();
    }
    ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

fn query(name: &str, t: RecordType, edns_size: Option<u16>) -> Message {
    let mut m = Message::query();
    // DoQ requires id 0; the others do not care
    m.metadata.id = 0;
    m.metadata.recursion_desired = true;
    m.add_query(Query::query(n(name), t));
    if let Some(size) = edns_size {
        let mut e = Edns::new();
        e.set_max_payload(size);
        m.set_edns(e);
    }
    m
}

fn assert_www(resp: &Message) {
    assert_eq!(resp.metadata.response_code, ResponseCode::NoError);
    assert!(resp.metadata.authoritative, "zone answers carry AA");
    assert!(!resp.metadata.truncation);
    assert_eq!(resp.answers.len(), 1);
    match &resp.answers[0].data {
        RData::A(a) => assert_eq!(a.0, Ipv4Addr::new(192, 0, 2, 10)),
        other => panic!("expected A, got {other:?}"),
    }
}

async fn framed_exchange<S: AsyncReadExt + AsyncWriteExt + Unpin>(
    s: &mut S,
    m: &Message,
) -> Message {
    let bytes = m.to_vec().unwrap();
    s.write_all(&(bytes.len() as u16).to_be_bytes())
        .await
        .unwrap();
    s.write_all(&bytes).await.unwrap();
    s.flush().await.unwrap();
    let mut len = [0u8; 2];
    s.read_exact(&mut len).await.unwrap();
    let mut buf = vec![0u8; u16::from_be_bytes(len) as usize];
    s.read_exact(&mut buf).await.unwrap();
    Message::from_vec(&buf).unwrap()
}

async fn udp_exchange(addr: SocketAddr, m: &Message) -> Message {
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    sock.send_to(&m.to_vec().unwrap(), addr).await.unwrap();
    let mut buf = vec![0u8; 65535];
    let (len, _) = tokio::time::timeout(DEADLINE, sock.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    Message::from_vec(&buf[..len]).unwrap()
}

/// One DoT exchange; returns the leaf cert the server presented and the reply.
async fn dot_exchange(
    addr: SocketAddr,
    cfg: ClientConfig,
    m: &Message,
) -> (CertificateDer<'static>, Message) {
    dot_try(addr, cfg, m).await.unwrap()
}

/// One DoT exchange; `Err` when the TLS handshake fails.
async fn dot_try(
    addr: SocketAddr,
    cfg: ClientConfig,
    m: &Message,
) -> std::io::Result<(CertificateDer<'static>, Message)> {
    let tcp = TcpStream::connect(addr).await.unwrap();
    let name = ServerName::try_from("localhost").unwrap();
    let mut tls = TlsConnector::from(Arc::new(cfg)).connect(name, tcp).await?;
    let leaf = tls.get_ref().1.peer_certificates().unwrap()[0]
        .clone()
        .into_owned();
    Ok((leaf, framed_exchange(&mut tls, m).await))
}

#[tokio::test]
async fn udp_answers() {
    let fx = start(&gen_cert(), &[ListenerKind::Udp]).await;
    let resp = udp_exchange(
        fx.addr(ListenerKind::Udp),
        &query("www.example.test.", RecordType::A, None),
    )
    .await;
    assert_www(&resp);
}

#[tokio::test]
async fn tcp_answers() {
    let fx = start(&gen_cert(), &[ListenerKind::Tcp]).await;
    let mut tcp = TcpStream::connect(fx.addr(ListenerKind::Tcp))
        .await
        .unwrap();
    let resp = framed_exchange(&mut tcp, &query("www.example.test.", RecordType::A, None)).await;
    assert_www(&resp);
}

#[tokio::test]
async fn dot_answers() {
    let pem = gen_cert();
    let fx = start(&pem, &[ListenerKind::Dot]).await;
    let (leaf, resp) = dot_exchange(
        fx.addr(ListenerKind::Dot),
        client_config(&[&pem]),
        &query("www.example.test.", RecordType::A, None),
    )
    .await;
    assert_eq!(leaf, pem.der);
    assert_www(&resp);
}

#[tokio::test]
async fn doq_answers() {
    let pem = gen_cert();
    let fx = start(&pem, &[ListenerKind::Doq]).await;
    let mut stream = QuicClientStream::builder()
        .crypto_config(client_config(&[&pem]))
        .build(fx.addr(ListenerKind::Doq), Arc::from("localhost"))
        .await
        .unwrap();
    let msg = query("www.example.test.", RecordType::A, None);
    let resp = tokio::time::timeout(DEADLINE, stream.send_message(msg.into()).next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_www(&resp);
}

#[tokio::test]
async fn doh3_answers() {
    let pem = gen_cert();
    let fx = start(&pem, &[ListenerKind::DohH3]).await;
    let mut stream = H3ClientStream::builder()
        .crypto_config(client_config(&[&pem]))
        .build(
            fx.addr(ListenerKind::DohH3),
            Arc::from("localhost"),
            Arc::from("/dns-query"),
        )
        .await
        .unwrap();
    let msg = query("www.example.test.", RecordType::A, None);
    let resp = tokio::time::timeout(DEADLINE, stream.send_message(msg.into()).next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_www(&resp);
}

#[tokio::test]
async fn udp_truncates_large_reply() {
    let fx = start(&gen_cert(), &[ListenerKind::Udp, ListenerKind::Tcp]).await;
    let udp = fx.addr(ListenerKind::Udp);

    // No EDNS: the limit is 512 bytes.
    let small = udp_exchange(udp, &query("big.example.test.", RecordType::TXT, None)).await;
    assert!(
        small.metadata.truncation,
        "reply over 512 bytes must set TC"
    );
    assert!(small.answers.len() < 60);

    // EDNS size too small for the answer: still truncated.
    let mid = udp_exchange(
        udp,
        &query("big.example.test.", RecordType::TXT, Some(1232)),
    )
    .await;
    assert!(
        mid.metadata.truncation,
        "reply over the advertised EDNS size must set TC"
    );

    // EDNS size large enough: the whole answer, no TC.
    let large = udp_exchange(
        udp,
        &query("big.example.test.", RecordType::TXT, Some(4096)),
    )
    .await;
    assert!(!large.metadata.truncation);
    assert_eq!(large.answers.len(), 60);

    // TCP always carries the full answer.
    let mut tcp = TcpStream::connect(fx.addr(ListenerKind::Tcp))
        .await
        .unwrap();
    let full = framed_exchange(&mut tcp, &query("big.example.test.", RecordType::TXT, None)).await;
    assert!(!full.metadata.truncation);
    assert_eq!(full.answers.len(), 60);
}

#[tokio::test]
async fn install_pem_swaps_served_cert() {
    let (a, b) = (gen_cert(), gen_cert());
    let fx = start(&a, &[ListenerKind::Dot]).await;
    let addr = fx.addr(ListenerKind::Dot);
    let q = query("www.example.test.", RecordType::A, None);

    let (leaf, resp) = dot_exchange(addr, client_config(&[&a, &b]), &q).await;
    assert_eq!(leaf, a.der);
    assert_www(&resp);

    install(&fx.store, &b);
    let (leaf, resp) = dot_exchange(addr, client_config(&[&a, &b]), &q).await;
    assert_eq!(leaf, b.der);
    assert_www(&resp);
}

#[tokio::test]
async fn half_written_cert_keeps_old() {
    let (a, b) = (gen_cert(), gen_cert());
    let fx = start(&a, &[ListenerKind::Dot]).await;
    let addr = fx.addr(ListenerKind::Dot);
    let q = query("www.example.test.", RecordType::A, None);

    // A cert cut off mid-write
    let half = &b.cert.as_bytes()[..b.cert.len() / 2];
    assert!(fx.store.install_pem(half, b.key.as_bytes()).is_err());
    for _ in 0..3 {
        let (leaf, resp) = dot_exchange(addr, client_config(&[&a, &b]), &q).await;
        assert_eq!(leaf, a.der, "garbage must not replace the served cert");
        assert_www(&resp);
    }
    assert!(fx.store.install_pem(b"not a pem", b"not a pem").is_err());
    let (leaf, _) = dot_exchange(addr, client_config(&[&a, &b]), &q).await;
    assert_eq!(leaf, a.der);

    // The finished pair is accepted
    install(&fx.store, &b);
    let (leaf, _) = dot_exchange(addr, client_config(&[&a, &b]), &q).await;
    assert_eq!(leaf, b.der);
}

#[tokio::test]
async fn dot_handshake_fails_with_empty_store_then_works_after_install() {
    let a = gen_cert();
    let fx = start_empty(&[ListenerKind::Dot, ListenerKind::Udp]).await;
    let addr = fx.addr(ListenerKind::Dot);
    let q = query("www.example.test.", RecordType::A, None);

    assert!(fx.store.info().is_none());
    assert!(dot_try(addr, client_config(&[&a]), &q).await.is_err());
    // Plain DNS answers with no certificate
    assert_www(&udp_exchange(fx.addr(ListenerKind::Udp), &q).await);

    install(&fx.store, &a);
    let (leaf, resp) = dot_exchange(addr, client_config(&[&a]), &q).await;
    assert_eq!(leaf, a.der);
    assert_www(&resp);
    assert_eq!(
        fx.store.info().unwrap().names,
        vec!["localhost".to_string()]
    );
}

#[tokio::test]
async fn install_pem_keeps_old_pair_on_mismatch() {
    let (a, b) = (gen_cert(), gen_cert());
    let fx = start(&a, &[ListenerKind::Dot]).await;
    let addr = fx.addr(ListenerKind::Dot);
    let q = query("www.example.test.", RecordType::A, None);

    assert!(
        fx.store
            .install_pem(b.cert.as_bytes(), a.key.as_bytes())
            .is_err()
    );
    let (leaf, _) = dot_exchange(addr, client_config(&[&a, &b]), &q).await;
    assert_eq!(leaf, a.der);
}
