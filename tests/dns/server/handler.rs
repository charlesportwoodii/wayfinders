use crate::support;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use hickory_proto::op::{Message, MessageType, OpCode, Query};
use hickory_proto::rr::{Name, RecordType};
use support::no_upstream::NoUpstream;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use wayfinder::config::{CacheConfig, ListenerConfig, ListenerKind, SharedConfig};
use wayfinder::dns::{DnsServer, Engine, Snapshot};
use wayfinder::metrics::MetricsRegistry;
use wayfinder::overrides::Overrides;
use wayfinder::tls::{CertStore, RingProvider};
use wayfinder::zone::Zone;

const ZONE: &str = "$TTL 300\n@ IN SOA ns1.example.test. admin.example.test. 1 3600 600 86400 60\n@ IN NS ns1.example.test.\nns1 IN A 192.0.2.1\nwww IN A 192.0.2.10\n";

async fn server(metrics: Arc<MetricsRegistry>, kinds: &[ListenerKind]) -> DnsServer {
    RingProvider::install();
    let z = Zone::parse("example.test.", ZONE).unwrap();
    metrics.relabel_zones(std::slice::from_ref(&z.origin));
    let snap = Snapshot {
        overrides: Overrides::parse("192.0.2.50 box.example.test\n").unwrap(),
        zones: [(z.origin.clone(), z)].into_iter().collect(),
        shared: SharedConfig {
            forwards: vec![],
            default_upstreams: vec![],
            cache: CacheConfig::default(),
        },
    };
    let engine = Arc::new(Engine::new(
        Arc::new(ArcSwap::from_pointee(snap)),
        Arc::new(NoUpstream),
    ));
    let listeners: Vec<ListenerConfig> = kinds
        .iter()
        .map(|k| ListenerConfig {
            addr: (Ipv4Addr::LOCALHOST, 0).into(),
            kind: *k,
        })
        .collect();
    DnsServer::spawn_with_query_log(engine, &listeners, CertStore::empty(), false, metrics)
        .await
        .unwrap()
}

fn addr(s: &DnsServer, kind: ListenerKind) -> SocketAddr {
    s.local_addrs()
        .into_iter()
        .find(|(k, _)| *k == kind)
        .unwrap()
        .1
}

fn query(name: &str) -> Vec<u8> {
    let mut m = Message::query();
    m.add_query(Query::query(Name::from_ascii(name).unwrap(), RecordType::A));
    m.to_vec().unwrap()
}

async fn udp_ask(to: SocketAddr, wire: &[u8]) -> Message {
    let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    sock.send_to(wire, to).await.unwrap();
    let mut buf = vec![0u8; 4096];
    let n = tokio::time::timeout(Duration::from_secs(5), sock.recv(&mut buf))
        .await
        .unwrap()
        .unwrap();
    Message::from_vec(&buf[..n]).unwrap()
}

#[tokio::test]
async fn udp_query_counts_listener_step_and_rcode() {
    let m = MetricsRegistry::new_shared();
    let s = server(m.clone(), &[ListenerKind::Udp]).await;
    udp_ask(addr(&s, ListenerKind::Udp), &query("www.example.test.")).await;
    let snap = m.snapshot();
    assert_eq!(
        snap.value(
            "dns_queries_total",
            &[("listener", "udp"), ("step", "zone"), ("rcode", "NOERROR")]
        ),
        Some(1.0)
    );
    assert_eq!(
        snap.value(
            "dns_zone_queries_total",
            &[("zone", "example.test"), ("rcode", "NOERROR")]
        ),
        Some(1.0)
    );
}

#[tokio::test]
async fn override_answer_is_not_a_zone_query() {
    let m = MetricsRegistry::new_shared();
    let s = server(m.clone(), &[ListenerKind::Udp]).await;
    udp_ask(addr(&s, ListenerKind::Udp), &query("box.example.test.")).await;
    let snap = m.snapshot();
    assert_eq!(
        snap.value(
            "dns_queries_total",
            &[
                ("listener", "udp"),
                ("step", "override"),
                ("rcode", "NOERROR")
            ]
        ),
        Some(1.0)
    );
    assert_eq!(
        snap.value(
            "dns_zone_queries_total",
            &[("zone", "example.test"), ("rcode", "NOERROR")]
        ),
        Some(0.0)
    );
}

#[tokio::test]
async fn notimp_is_counted_as_drop_and_error_step() {
    let m = MetricsRegistry::new_shared();
    let s = server(m.clone(), &[ListenerKind::Udp]).await;
    let mut msg = Message::query();
    msg.metadata.op_code = OpCode::Status;
    msg.metadata.message_type = MessageType::Query;
    msg.add_query(Query::query(
        Name::from_ascii("www.example.test.").unwrap(),
        RecordType::A,
    ));
    udp_ask(addr(&s, ListenerKind::Udp), &msg.to_vec().unwrap()).await;
    let snap = m.snapshot();
    assert_eq!(
        snap.value(
            "dns_dropped_total",
            &[("listener", "udp"), ("reason", "notimp")]
        ),
        Some(1.0)
    );
    assert_eq!(
        snap.value(
            "dns_queries_total",
            &[("listener", "udp"), ("step", "error"), ("rcode", "NOTIMP")]
        ),
        Some(1.0)
    );
}

#[tokio::test]
async fn tcp_query_and_connection_gauge() {
    let m = MetricsRegistry::new_shared();
    let s = server(m.clone(), &[ListenerKind::Tcp]).await;
    let mut tcp = TcpStream::connect(addr(&s, ListenerKind::Tcp))
        .await
        .unwrap();
    let wire = query("www.example.test.");
    let mut framed = (wire.len() as u16).to_be_bytes().to_vec();
    framed.extend_from_slice(&wire);
    tcp.write_all(&framed).await.unwrap();
    let mut len = [0u8; 2];
    tcp.read_exact(&mut len).await.unwrap();
    let mut body = vec![0u8; u16::from_be_bytes(len) as usize];
    tcp.read_exact(&mut body).await.unwrap();
    assert_eq!(
        m.snapshot()
            .value("dns_stream_connections", &[("listener", "tcp")]),
        Some(1.0)
    );
    assert_eq!(
        m.snapshot().value(
            "dns_queries_total",
            &[("listener", "tcp"), ("step", "zone"), ("rcode", "NOERROR")]
        ),
        Some(1.0)
    );
    drop(tcp);
    let t = std::time::Instant::now();
    while m
        .snapshot()
        .value("dns_stream_connections", &[("listener", "tcp")])
        != Some(0.0)
    {
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "gauge never went back to 0"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn tcp_frame_that_is_not_dns_counts_formerr() {
    let m = MetricsRegistry::new_shared();
    let s = server(m.clone(), &[ListenerKind::Tcp]).await;
    let mut tcp = TcpStream::connect(addr(&s, ListenerKind::Tcp))
        .await
        .unwrap();
    tcp.write_all(&[0, 3, 1, 2, 3]).await.unwrap();
    let t = std::time::Instant::now();
    while m.snapshot().value(
        "dns_dropped_total",
        &[("listener", "tcp"), ("reason", "formerr")],
    ) != Some(1.0)
    {
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "formerr drop never counted"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
