use crate::support;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hickory_proto::op::{Query, ResponseCode};
use hickory_proto::rr::rdata::A;
use hickory_proto::rr::{Name, RData, Record, RecordType};
use rustls::RootCertStore;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use support::fake_dns::FakeDns;
use wayfinder::config::{CacheConfig, ForwardZone, Protocol, SharedConfig, Upstream};
use wayfinder::dns::{ForwardError, Forwarder, PoolId, UpstreamPools};

fn n(s: &str) -> Name {
    Name::from_ascii(s).unwrap()
}

fn a_record(name: &str, ip: [u8; 4], ttl: u32) -> (Name, RecordType, Vec<Record>) {
    let rec = Record::from_rdata(n(name), ttl, RData::A(A(Ipv4Addr::from(ip))));
    (n(name), RecordType::A, vec![rec])
}

fn upstream(addr: SocketAddr) -> Upstream {
    Upstream {
        addr,
        protocol: Protocol::Udp,
        tls_name: None,
    }
}

fn config(default: Vec<Upstream>, forwards: Vec<ForwardZone>, max_ttl: u32) -> SharedConfig {
    SharedConfig {
        forwards,
        default_upstreams: default,
        cache: CacheConfig { max_ttl, size: 100 },
    }
}

fn q(name: &str) -> Query {
    Query::query(n(name), RecordType::A)
}

/// The first A address in the answer, or panic.
async fn ask(pools: &UpstreamPools, pool: &PoolId, name: &str) -> (Ipv4Addr, u32) {
    let f = pools.forward(pool, &q(name)).await.expect("forward failed");
    assert_eq!(f.rcode, ResponseCode::NoError);
    match f.answers[0].data.clone() {
        RData::A(a) => (a.0, f.answers[0].ttl),
        other => panic!("unexpected {other:?}"),
    }
}

const PROBE: Duration = Duration::from_millis(100);
const SETTLE: Duration = Duration::from_millis(500);
// A probe to a closed UDP port does not always get a fast ICMP refusal, so it can run to the
// full exchange timeout (2 s) before the pool marks the upstream down or up.
const HEALTH_LIMIT: Duration = Duration::from_secs(10);

/// Poll the pool health until it equals `want`; panic with the last value after `limit`.
async fn health_is(pools: &UpstreamPools, want: &[bool], limit: Duration) {
    let t = Instant::now();
    loop {
        let now: Vec<bool> = pools.health().iter().map(|(_, up)| *up).collect();
        if now == want {
            return;
        }
        assert!(
            t.elapsed() < limit,
            "health stayed {now:?}, wanted {want:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn uses_first_healthy_in_order() {
    let s1 = FakeDns::start(vec![a_record("a.example.test.", [192, 0, 2, 1], 60)]).await;
    let s2 = FakeDns::start(vec![a_record("a.example.test.", [192, 0, 2, 2], 60)]).await;
    let pools = UpstreamPools::new(&config(
        vec![upstream(s1.addr()), upstream(s2.addr())],
        vec![],
        300,
    ));
    let probe = pools.spawn_health(PROBE);
    tokio::time::sleep(SETTLE).await;

    let (ip, _) = ask(&pools, &PoolId::Default, "a.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 1));
    assert!(pools.health().iter().all(|(_, up)| *up));
    probe.abort();
}

#[tokio::test]
async fn dead_first_upstream_skipped_after_probe() {
    let mut s1 = FakeDns::start(vec![
        a_record("b1.example.test.", [192, 0, 2, 1], 60),
        a_record("b2.example.test.", [192, 0, 2, 1], 60),
    ])
    .await;
    let s2 = FakeDns::start(vec![
        a_record("b1.example.test.", [192, 0, 2, 2], 60),
        a_record("b2.example.test.", [192, 0, 2, 2], 60),
    ])
    .await;
    let pools = UpstreamPools::new(&config(
        vec![upstream(s1.addr()), upstream(s2.addr())],
        vec![],
        300,
    ));
    let probe = pools.spawn_health(PROBE);
    tokio::time::sleep(SETTLE).await;

    s1.stop().await;
    health_is(&pools, &[false, true], HEALTH_LIMIT).await;

    assert_eq!(
        pools.health().iter().map(|(_, up)| *up).collect::<Vec<_>>(),
        vec![false, true]
    );
    for name in ["b1.example.test.", "b2.example.test."] {
        let t = Instant::now();
        let (ip, _) = ask(&pools, &PoolId::Default, name).await;
        assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 2));
        // Well under the 2 s a dead first upstream would cost.
        assert!(
            t.elapsed() < Duration::from_secs(1),
            "took {:?}",
            t.elapsed()
        );
    }
    probe.abort();
}

#[tokio::test]
async fn upstream_returns_after_recovery() {
    let mut s1 = FakeDns::start(vec![
        a_record("c1.example.test.", [192, 0, 2, 1], 60),
        a_record("c2.example.test.", [192, 0, 2, 1], 60),
    ])
    .await;
    let s2 = FakeDns::start(vec![
        a_record("c1.example.test.", [192, 0, 2, 2], 60),
        a_record("c2.example.test.", [192, 0, 2, 2], 60),
    ])
    .await;
    let pools = UpstreamPools::new(&config(
        vec![upstream(s1.addr()), upstream(s2.addr())],
        vec![],
        300,
    ));
    let probe = pools.spawn_health(PROBE);

    s1.stop().await;
    health_is(&pools, &[false, true], HEALTH_LIMIT).await;
    let (ip, _) = ask(&pools, &PoolId::Default, "c1.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 2));

    s1.start_again().await;
    health_is(&pools, &[true, true], HEALTH_LIMIT).await;
    let (ip, _) = ask(&pools, &PoolId::Default, "c2.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 1));
    probe.abort();
}

#[tokio::test]
async fn all_unhealthy_still_tries_every_upstream_in_order() {
    let mut s1 = FakeDns::start(vec![a_record("d.example.test.", [192, 0, 2, 1], 60)]).await;
    let mut s2 = FakeDns::start(vec![a_record("d.example.test.", [192, 0, 2, 2], 60)]).await;
    let pools = UpstreamPools::new(&config(
        vec![upstream(s1.addr()), upstream(s2.addr())],
        vec![],
        300,
    ));
    let probe = pools.spawn_health(PROBE);
    s1.stop().await;
    s2.stop().await;
    health_is(&pools, &[false, false], HEALTH_LIMIT).await;
    probe.abort();
    assert!(pools.health().iter().all(|(_, up)| !*up));

    // Server 2 is back, but no probe has marked it healthy yet: the pool still tries it.
    s2.start_again().await;
    let (ip, _) = ask(&pools, &PoolId::Default, "d.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 2));
}

#[tokio::test]
async fn cache_hit_avoids_upstream() {
    let s1 = FakeDns::start(vec![a_record("e.example.test.", [192, 0, 2, 1], 60)]).await;
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 300));

    ask(&pools, &PoolId::Default, "e.example.test.").await;
    ask(&pools, &PoolId::Default, "E.Example.Test.").await;
    assert_eq!(s1.query_count(), 1);
}

#[tokio::test]
async fn cache_caps_ttl() {
    let s1 = FakeDns::start(vec![a_record("f.example.test.", [192, 0, 2, 1], 300)]).await;
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 30));

    let (_, ttl) = ask(&pools, &PoolId::Default, "f.example.test.").await;
    assert!(ttl <= 30, "ttl {ttl}");
    let (_, ttl) = ask(&pools, &PoolId::Default, "f.example.test.").await;
    assert!(ttl <= 30, "ttl {ttl}");
    assert_eq!(s1.query_count(), 1);

    // Jump the clock 31 s, then run on real time again so the socket wait is not skewed.
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(31)).await;
    tokio::time::resume();

    let (_, ttl) = ask(&pools, &PoolId::Default, "f.example.test.").await;
    assert!(ttl <= 30, "ttl {ttl}");
    assert_eq!(s1.query_count(), 2);
}

#[tokio::test]
async fn reconfigure_swaps_pools() {
    let s1 = FakeDns::start(vec![a_record("g.example.test.", [192, 0, 2, 1], 60)]).await;
    let s2 = FakeDns::start(vec![a_record("g.example.test.", [192, 0, 2, 2], 60)]).await;
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 300));
    let (ip, _) = ask(&pools, &PoolId::Default, "g.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 1));

    pools.reconfigure(&config(vec![upstream(s2.addr())], vec![], 300));
    let (ip, _) = ask(&pools, &PoolId::Default, "g.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 2));
    assert_eq!(pools.health().len(), 1);
    assert_eq!(pools.health()[0].0.addr, s2.addr());
}

#[tokio::test]
async fn forward_pool_name_ignores_trailing_dot_and_case() {
    let s1 = FakeDns::start(vec![a_record("h.lab.", [192, 0, 2, 1], 60)]).await;
    let s2 = FakeDns::start(vec![a_record("h.dev.", [192, 0, 2, 2], 60)]).await;
    let zones = vec![
        ForwardZone {
            name: n("lab"),
            upstreams: vec![upstream(s1.addr())],
        },
        ForwardZone {
            name: n("DEV."),
            upstreams: vec![upstream(s2.addr())],
        },
    ];
    let pools = UpstreamPools::new(&config(vec![], zones, 300));

    let (ip, _) = ask(&pools, &PoolId::Forward(n("lab.")), "h.lab.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 1));
    let (ip, _) = ask(&pools, &PoolId::Forward(n("dev")), "h.dev.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 2));
    let (ip, _) = ask(&pools, &PoolId::Forward(n("Lab")), "h.lab.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 1));
}

#[tokio::test]
async fn unknown_pool_and_dead_pool_fail() {
    // A bound socket that never answers: no other test can take the port, and the result
    // does not depend on the OS sending an ICMP refusal.
    let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let dead = silent.local_addr().unwrap();
    let pools = UpstreamPools::new(&config(vec![upstream(dead)], vec![], 300));

    let e = pools
        .forward(&PoolId::Forward(n("nope.")), &q("x.nope."))
        .await;
    assert!(matches!(e, Err(ForwardError::Failed(_))));
    let e = pools.forward(&PoolId::Default, &q("x.example.test.")).await;
    assert!(matches!(e, Err(ForwardError::Failed(_))));
}

fn dot_fixture() -> (Arc<rustls::ServerConfig>, RootCertStore) {
    wayfinder::tls::RingProvider::install();
    let ck = rcgen::generate_simple_self_signed(vec!["dot.example.test".to_string()]).unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(ck.signing_key.serialize_der()));
    let server = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![ck.cert.der().clone()], key)
        .unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(ck.cert.der().clone()).unwrap();
    (Arc::new(server), roots)
}

#[tokio::test]
async fn tls_upstream_uses_tls_name() {
    let (server_cfg, roots) = dot_fixture();
    let dot = FakeDns::start_tls(
        vec![a_record("t.example.test.", [192, 0, 2, 9], 60)],
        server_cfg,
    )
    .await;

    let good = Upstream {
        addr: dot.addr(),
        protocol: Protocol::Tls,
        tls_name: Some("dot.example.test".into()),
    };
    let pools = UpstreamPools::with_tls_roots(&config(vec![good], vec![], 300), roots.clone());
    let (ip, _) = ask(&pools, &PoolId::Default, "t.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 9));

    // A name the certificate does not cover must fail.
    let bad = Upstream {
        addr: dot.addr(),
        protocol: Protocol::Tls,
        tls_name: Some("other.example.test".into()),
    };
    let pools = UpstreamPools::with_tls_roots(&config(vec![bad], vec![], 300), roots);
    let e = pools.forward(&PoolId::Default, &q("t.example.test.")).await;
    assert!(matches!(e, Err(ForwardError::Failed(_))));
}

#[tokio::test]
async fn reply_with_wrong_question_is_ignored() {
    let s1 =
        FakeDns::start_wrong_question(vec![a_record("w.example.test.", [192, 0, 2, 1], 60)]).await;
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 300));

    let e = pools.forward(&PoolId::Default, &q("w.example.test.")).await;
    assert!(matches!(e, Err(ForwardError::Failed(_))), "{e:?}");
    // Nothing was cached under the asked name.
    assert_eq!(s1.query_count(), 1);
    let _ = pools.forward(&PoolId::Default, &q("w.example.test.")).await;
    assert_eq!(s1.query_count(), 2);
}

#[tokio::test]
async fn dot_connection_is_reused_and_reopened_after_close() {
    let (server_cfg, roots) = dot_fixture();
    let dot = FakeDns::start_tls(
        (0..8)
            .map(|i| a_record(&format!("r{i}.example.test."), [192, 0, 2, 10 + i], 60))
            .collect(),
        server_cfg,
    )
    .await;
    let up = Upstream {
        addr: dot.addr(),
        protocol: Protocol::Tls,
        tls_name: Some("dot.example.test".into()),
    };
    let pools = UpstreamPools::with_tls_roots(&config(vec![up], vec![], 300), roots);
    for i in 0..5 {
        let (ip, _) = ask(&pools, &PoolId::Default, &format!("r{i}.example.test.")).await;
        assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 10 + i as u8));
    }
    assert_eq!(
        dot.connection_count(),
        1,
        "five forwards share one connection"
    );

    // The server closes the stream; the next forward reconnects and still succeeds.
    dot.close_connections();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (ip, _) = ask(&pools, &PoolId::Default, "r5.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 15));
    assert_eq!(dot.connection_count(), 2);
    let (ip, _) = ask(&pools, &PoolId::Default, "r6.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 16));
    assert_eq!(dot.connection_count(), 2);
}
