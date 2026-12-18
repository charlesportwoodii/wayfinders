use crate::support;

use std::net::{Ipv4Addr, SocketAddr};

use hickory_proto::op::{Query, ResponseCode};
use hickory_proto::rr::rdata::A;
use hickory_proto::rr::{Name, RData, Record, RecordType};
use support::fake_dns::FakeDns;
use wayfinder::config::{CacheConfig, Protocol, SharedConfig, Upstream};
use wayfinder::dns::{Forwarder, PoolId, UpstreamPools};
use wayfinder::metrics::MetricsRegistry;

fn upstream(addr: SocketAddr) -> Upstream {
    Upstream {
        addr,
        protocol: Protocol::Udp,
        tls_name: None,
    }
}

fn answer(name: &str) -> (Name, RecordType, Vec<Record>) {
    let n = Name::from_ascii(name).unwrap();
    let rec = Record::from_rdata(n.clone(), 60, RData::A(A(Ipv4Addr::new(192, 0, 2, 2))));
    (n, RecordType::A, vec![rec])
}

#[tokio::test]
async fn upstream_attempts_and_cache_are_counted() {
    let bad = FakeDns::start_rcode(vec![], ResponseCode::ServFail).await;
    let good = FakeDns::start(vec![answer("m.example.test.")]).await;
    let pools = UpstreamPools::new(&SharedConfig {
        forwards: vec![],
        default_upstreams: vec![upstream(bad.addr()), upstream(good.addr())],
        cache: CacheConfig::default(),
    });
    let m = MetricsRegistry::new_shared();
    pools.attach_metrics(m.clone());
    let q = Query::query(Name::from_ascii("m.example.test.").unwrap(), RecordType::A);
    pools.forward(&PoolId::Default, &q).await.unwrap();
    pools.forward(&PoolId::Default, &q).await.unwrap();
    let s = m.snapshot();
    let (b, g) = (bad.addr().to_string(), good.addr().to_string());
    assert_eq!(
        s.value(
            "upstream_attempts_total",
            &[
                ("pool", "default"),
                ("upstream", &b),
                ("result", "servfail")
            ]
        ),
        Some(1.0)
    );
    assert_eq!(
        s.value(
            "upstream_attempts_total",
            &[("pool", "default"), ("upstream", &g), ("result", "ok")]
        ),
        Some(1.0)
    );
    assert_eq!(
        s.value("cache_lookups_total", &[("result", "miss")]),
        Some(1.0)
    );
    assert_eq!(
        s.value("cache_lookups_total", &[("result", "fresh")]),
        Some(1.0)
    );
    assert_eq!(
        s.value("upstream_healthy", &[("pool", "default"), ("upstream", &g)]),
        Some(1.0)
    );
}

#[tokio::test]
async fn silent_upstream_counts_timeout() {
    let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = silent.local_addr().unwrap();
    let pools = UpstreamPools::new(&SharedConfig {
        forwards: vec![],
        default_upstreams: vec![upstream(addr)],
        cache: CacheConfig::default(),
    });
    let m = MetricsRegistry::new_shared();
    pools.attach_metrics(m.clone());
    let q = Query::query(Name::from_ascii("t.example.test.").unwrap(), RecordType::A);
    assert!(pools.forward(&PoolId::Default, &q).await.is_err());
    let a = addr.to_string();
    assert_eq!(
        m.snapshot().value(
            "upstream_attempts_total",
            &[("pool", "default"), ("upstream", &a), ("result", "timeout")]
        ),
        Some(1.0)
    );
}
