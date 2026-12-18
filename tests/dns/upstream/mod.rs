mod forward_log;
mod hedge;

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
    // Nothing was cached under the asked name: the second forward asks the upstream again.
    let first = s1.query_count();
    assert!(first >= 1);
    let _ = pools.forward(&PoolId::Default, &q("w.example.test.")).await;
    assert!(s1.query_count() > first);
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

#[tokio::test]
async fn silent_first_upstream_is_hedged() {
    let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let s2 = FakeDns::start(vec![a_record("hg.example.test.", [192, 0, 2, 2], 60)]).await;
    let pools = UpstreamPools::new(&config(
        vec![upstream(silent.local_addr().unwrap()), upstream(s2.addr())],
        vec![],
        300,
    ));

    let t = Instant::now();
    let (ip, _) = ask(&pools, &PoolId::Default, "hg.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 2));
    assert!(
        t.elapsed() < Duration::from_secs(1),
        "took {:?}",
        t.elapsed()
    );
}

#[tokio::test]
async fn udp_resend_recovers_a_lost_datagram() {
    let s1 =
        FakeDns::start_drop_first(vec![a_record("rs.example.test.", [192, 0, 2, 1], 60)]).await;
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 300));

    let t = Instant::now();
    let (ip, _) = ask(&pools, &PoolId::Default, "rs.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 1));
    assert!(
        t.elapsed() < Duration::from_secs(1),
        "took {:?}",
        t.elapsed()
    );
}

#[tokio::test]
async fn servfail_reply_moves_to_next_upstream() {
    let s1 = FakeDns::start_rcode(vec![], ResponseCode::ServFail).await;
    let s2 = FakeDns::start(vec![a_record("sf.example.test.", [192, 0, 2, 2], 60)]).await;
    let pools = UpstreamPools::new(&config(
        vec![upstream(s1.addr()), upstream(s2.addr())],
        vec![],
        300,
    ));

    let t = Instant::now();
    let (ip, _) = ask(&pools, &PoolId::Default, "sf.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 2));
    assert!(
        t.elapsed() < Duration::from_secs(1),
        "took {:?}",
        t.elapsed()
    );
}

#[tokio::test]
async fn all_servfail_returns_servfail_uncached() {
    let s1 = FakeDns::start_rcode(vec![], ResponseCode::ServFail).await;
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 300));

    let f = pools
        .forward(&PoolId::Default, &q("sv.example.test."))
        .await
        .expect("the upstream's SERVFAIL comes back as a reply");
    assert_eq!(f.rcode, ResponseCode::ServFail);
    let _ = pools
        .forward(&PoolId::Default, &q("sv.example.test."))
        .await;
    assert_eq!(s1.query_count(), 2);
}

#[tokio::test]
async fn dead_pool_fails_within_deadline() {
    let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let pools = UpstreamPools::new(&config(
        vec![upstream(silent.local_addr().unwrap())],
        vec![],
        300,
    ));

    let t = Instant::now();
    let e = pools
        .forward(&PoolId::Default, &q("dd.example.test."))
        .await;
    assert!(matches!(e, Err(ForwardError::Failed(_))), "{e:?}");
    assert!(
        t.elapsed() < Duration::from_millis(3500),
        "took {:?}",
        t.elapsed()
    );
}

/// Ask once so the answer (ttl 60) is cached, then move the clock past its TTL.
async fn cache_then_expire(pools: &UpstreamPools, name: &str) {
    let (_, ttl) = ask(pools, &PoolId::Default, name).await;
    assert_eq!(ttl, 60);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(61)).await;
    tokio::time::resume();
}

#[tokio::test]
async fn stale_answer_when_upstreams_fail() {
    let mut s1 = FakeDns::start(vec![a_record("st.example.test.", [192, 0, 2, 1], 60)]).await;
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 300));
    cache_then_expire(&pools, "st.example.test.").await;
    s1.stop().await;

    let (ip, ttl) = ask(&pools, &PoolId::Default, "st.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 1));
    assert_eq!(ttl, 30);
}

#[tokio::test]
async fn stale_answer_after_client_timer() {
    let s1 = FakeDns::start(vec![a_record("ct.example.test.", [192, 0, 2, 1], 60)]).await;
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 300));
    cache_then_expire(&pools, "ct.example.test.").await;
    s1.set_silent(true);

    let t = Instant::now();
    let (ip, ttl) = ask(&pools, &PoolId::Default, "ct.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 1));
    assert_eq!(ttl, 30);
    assert!(
        t.elapsed() < Duration::from_millis(2500),
        "took {:?}",
        t.elapsed()
    );
}

#[tokio::test]
async fn reconfigure_drops_stale_entries() {
    let s1 = FakeDns::start(vec![a_record("rc.example.test.", [192, 0, 2, 1], 60)]).await;
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 300));
    cache_then_expire(&pools, "rc.example.test.").await;
    s1.set_silent(true);
    pools.reconfigure(&config(vec![upstream(s1.addr())], vec![], 301));

    let e = pools
        .forward(&PoolId::Default, &q("rc.example.test."))
        .await;
    assert!(matches!(e, Err(ForwardError::Failed(_))), "{e:?}");
}

#[tokio::test]
async fn background_race_refreshes_cache() {
    let s1 = FakeDns::start(vec![a_record("bg.example.test.", [192, 0, 2, 1], 60)]).await;
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 300));
    cache_then_expire(&pools, "bg.example.test.").await;
    // Slower than the client-response timer, faster than the attempt timeout.
    s1.set_delay(Duration::from_millis(1900));

    let (_, ttl) = ask(&pools, &PoolId::Default, "bg.example.test.").await;
    assert_eq!(ttl, 30, "the timer answers stale");
    tokio::time::sleep(Duration::from_millis(600)).await;
    let (_, ttl) = ask(&pools, &PoolId::Default, "bg.example.test.").await;
    assert!(
        ttl > 30,
        "the background race stored a fresh answer, ttl {ttl}"
    );
}

fn dot_upstream(addr: SocketAddr) -> Upstream {
    Upstream {
        addr,
        protocol: Protocol::Tls,
        tls_name: Some("dot.example.test".into()),
    }
}

#[tokio::test]
async fn dot_burst_shares_at_most_two_connections() {
    let (server_cfg, roots) = dot_fixture();
    let dot = FakeDns::start_tls(
        (0..20)
            .map(|i| a_record(&format!("p{i}.example.test."), [192, 0, 2, 100 + i], 60))
            .collect(),
        server_cfg,
    )
    .await;
    let pools =
        UpstreamPools::with_tls_roots(&config(vec![dot_upstream(dot.addr())], vec![], 300), roots);

    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..20u8 {
        let pools = pools.clone();
        tasks.spawn(async move {
            let (ip, _) = ask(&pools, &PoolId::Default, &format!("p{i}.example.test.")).await;
            assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 100 + i));
        });
    }
    while let Some(done) = tasks.join_next().await {
        done.unwrap();
    }
    assert!(
        dot.connection_count() <= 2,
        "{} connections for one burst",
        dot.connection_count()
    );
}

#[tokio::test]
async fn dot_reconnect_after_close_is_fast() {
    let (server_cfg, roots) = dot_fixture();
    let dot = FakeDns::start_tls(
        vec![
            a_record("k1.example.test.", [192, 0, 2, 1], 60),
            a_record("k2.example.test.", [192, 0, 2, 2], 60),
        ],
        server_cfg,
    )
    .await;
    let pools =
        UpstreamPools::with_tls_roots(&config(vec![dot_upstream(dot.addr())], vec![], 300), roots);
    ask(&pools, &PoolId::Default, "k1.example.test.").await;

    dot.close_connections();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let t = Instant::now();
    let (ip, _) = ask(&pools, &PoolId::Default, "k2.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 2));
    assert!(
        t.elapsed() < Duration::from_secs(1),
        "took {:?}",
        t.elapsed()
    );
}

#[tokio::test]
async fn dot_reply_with_wrong_question_fails() {
    let (server_cfg, roots) = dot_fixture();
    let dot = FakeDns::start_tls_wrong_question(
        vec![a_record("wq.example.test.", [192, 0, 2, 1], 60)],
        server_cfg,
    )
    .await;
    let pools =
        UpstreamPools::with_tls_roots(&config(vec![dot_upstream(dot.addr())], vec![], 300), roots);

    let e = pools
        .forward(&PoolId::Default, &q("wq.example.test."))
        .await;
    assert!(matches!(e, Err(ForwardError::Failed(_))), "{e:?}");
}

#[tokio::test]
async fn dot_dead_pipe_with_queries_in_flight_reopens_within_pool_max() {
    let (server_cfg, roots) = dot_fixture();
    let dot = FakeDns::start_tls(
        (0..11)
            .map(|i| a_record(&format!("f{i}.example.test."), [192, 0, 2, 150 + i], 60))
            .collect(),
        server_cfg,
    )
    .await;
    let pools =
        UpstreamPools::with_tls_roots(&config(vec![dot_upstream(dot.addr())], vec![], 300), roots);
    ask(&pools, &PoolId::Default, "f0.example.test.").await;
    assert_eq!(dot.connection_count(), 1);

    // Ten queries wait on the open connection, then the server drops it.
    dot.set_silent(true);
    let mut tasks = tokio::task::JoinSet::new();
    for i in 1..11u8 {
        let pools = pools.clone();
        tasks.spawn(async move {
            let (ip, _) = ask(&pools, &PoolId::Default, &format!("f{i}.example.test.")).await;
            assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 150 + i));
        });
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    dot.set_silent(false);
    dot.close_connections();
    while let Some(done) = tasks.join_next().await {
        done.unwrap();
    }
    assert!(
        dot.connection_count() <= 3,
        "{} connections: the dead one plus at most two new",
        dot.connection_count()
    );
}

#[tokio::test]
async fn reconfigure_with_same_config_keeps_stale_entries() {
    let s1 = FakeDns::start(vec![a_record("sm.example.test.", [192, 0, 2, 1], 60)]).await;
    let cfg = config(vec![upstream(s1.addr())], vec![], 300);
    let pools = UpstreamPools::new(&cfg);
    cache_then_expire(&pools, "sm.example.test.").await;
    s1.set_silent(true);
    // A zone or override edit hands the same shared config over again.
    pools.reconfigure(&cfg);

    let (ip, ttl) = ask(&pools, &PoolId::Default, "sm.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 1));
    assert_eq!(ttl, 30);
}

#[tokio::test]
async fn race_from_before_reconfigure_is_not_stored() {
    let s1 = FakeDns::start(vec![a_record("rr.example.test.", [192, 0, 2, 1], 60)]).await;
    let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 300));
    cache_then_expire(&pools, "rr.example.test.").await;
    s1.set_delay(Duration::from_millis(1900));

    // The timer answers stale; the race to the old upstream keeps running.
    let (_, ttl) = ask(&pools, &PoolId::Default, "rr.example.test.").await;
    assert_eq!(ttl, 30);
    pools.reconfigure(&config(
        vec![upstream(silent.local_addr().unwrap())],
        vec![],
        300,
    ));
    tokio::time::sleep(Duration::from_millis(600)).await;

    let e = pools
        .forward(&PoolId::Default, &q("rr.example.test."))
        .await;
    assert!(
        matches!(e, Err(ForwardError::Failed(_))),
        "the old upstream's late answer was stored in the new cache: {e:?}"
    );
}

#[tokio::test]
async fn dot_stuck_connection_is_replaced() {
    let (server_cfg, roots) = dot_fixture();
    let dot = FakeDns::start_tls(
        vec![
            a_record("sk1.example.test.", [192, 0, 2, 1], 60),
            a_record("sk2.example.test.", [192, 0, 2, 2], 60),
            a_record("sk3.example.test.", [192, 0, 2, 3], 60),
        ],
        server_cfg,
    )
    .await;
    let pools =
        UpstreamPools::with_tls_roots(&config(vec![dot_upstream(dot.addr())], vec![], 300), roots);
    ask(&pools, &PoolId::Default, "sk1.example.test.").await;

    dot.stall_connections();
    let e = pools
        .forward(&PoolId::Default, &q("sk2.example.test."))
        .await;
    assert!(matches!(e, Err(ForwardError::Failed(_))), "{e:?}");

    let t = Instant::now();
    let (ip, _) = ask(&pools, &PoolId::Default, "sk3.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 3));
    assert!(
        t.elapsed() < Duration::from_secs(1),
        "took {:?}",
        t.elapsed()
    );
    assert_eq!(dot.connection_count(), 2);
}

#[tokio::test]
async fn stale_refresh_window_answers_at_once() {
    let s1 = FakeDns::start(vec![a_record("wn.example.test.", [192, 0, 2, 1], 60)]).await;
    let pools = UpstreamPools::new(&config(vec![upstream(s1.addr())], vec![], 300));
    cache_then_expire(&pools, "wn.example.test.").await;
    s1.set_silent(true);

    // The first stale answer waits for the timer; its race then fails and marks the name.
    let (_, ttl) = ask(&pools, &PoolId::Default, "wn.example.test.").await;
    assert_eq!(ttl, 30);
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let t = Instant::now();
    let (ip, ttl) = ask(&pools, &PoolId::Default, "wn.example.test.").await;
    assert_eq!(ip, Ipv4Addr::new(192, 0, 2, 1));
    assert_eq!(ttl, 30);
    assert!(
        t.elapsed() < Duration::from_millis(200),
        "inside the window a stale answer goes out at once, took {:?}",
        t.elapsed()
    );

    // After the window the name is raced again, so the answer waits for the timer.
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(31)).await;
    tokio::time::resume();
    let t = Instant::now();
    let (_, ttl) = ask(&pools, &PoolId::Default, "wn.example.test.").await;
    assert_eq!(ttl, 30);
    assert!(
        t.elapsed() >= Duration::from_millis(1500),
        "after the window the upstream is asked again, took {:?}",
        t.elapsed()
    );
}
