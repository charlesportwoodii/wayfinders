use std::net::Ipv4Addr;
use std::time::Duration;

use hickory_proto::op::{Query, ResponseCode};
use hickory_proto::rr::rdata::{A, SOA};
use hickory_proto::rr::{Name, RData, Record, RecordType};
use wayfinder::config::CacheConfig;
use wayfinder::dns::{Cache, CacheHit, Forwarded};

fn n(s: &str) -> Name {
    Name::from_ascii(s).unwrap()
}

fn q(name: &str) -> Query {
    Query::query(n(name), RecordType::A)
}

fn answer(name: &str, ttl: u32) -> Forwarded {
    Forwarded {
        rcode: ResponseCode::NoError,
        answers: vec![Record::from_rdata(
            n(name),
            ttl,
            RData::A(A(Ipv4Addr::new(192, 0, 2, 1))),
        )],
        authority: Vec::new(),
    }
}

fn ttls(f: &Forwarded) -> Vec<u32> {
    f.answers
        .iter()
        .chain(&f.authority)
        .map(|r| r.ttl)
        .collect()
}

#[tokio::test(start_paused = true)]
async fn fresh_hit_counts_ttl_down() {
    let cache = Cache::new(100, 300);
    cache.put(&q("a.example.test."), &answer("a.example.test.", 60));
    tokio::time::advance(Duration::from_secs(10)).await;

    match cache.get(&q("a.example.test.")) {
        Some(CacheHit::Fresh(f)) => assert_eq!(ttls(&f), vec![50]),
        other => panic!("wanted a fresh hit, got {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn expired_entry_is_stale_with_stale_ttl() {
    let cache = Cache::new(100, 300);
    cache.put(&q("b.example.test."), &answer("b.example.test.", 60));
    tokio::time::advance(Duration::from_secs(61)).await;

    match cache.get(&q("b.example.test.")) {
        Some(CacheHit::Stale(f)) => {
            assert_eq!(f.rcode, ResponseCode::NoError);
            assert_eq!(ttls(&f), vec![Cache::STALE_TTL]);
            assert_eq!(Cache::STALE_TTL, 30);
        }
        other => panic!("wanted a stale hit, got {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn stale_entry_gone_after_window() {
    let cache = Cache::new(100, 300);
    cache.put(&q("c.example.test."), &answer("c.example.test.", 60));
    assert_eq!(Cache::STALE_WINDOW, Duration::from_secs(86_400));
    tokio::time::advance(Duration::from_secs(60 + 86_400 + 1)).await;

    assert!(cache.get(&q("c.example.test.")).is_none());
}

#[tokio::test(start_paused = true)]
async fn stale_nxdomain_keeps_rcode() {
    let cache = Cache::new(100, 300);
    let soa = SOA::new(
        n("ns.example.test."),
        n("hostmaster.example.test."),
        1,
        3600,
        600,
        86_400,
        60,
    );
    let f = Forwarded {
        rcode: ResponseCode::NXDomain,
        answers: Vec::new(),
        authority: vec![Record::from_rdata(n("example.test."), 60, RData::SOA(soa))],
    };
    cache.put(&q("gone.example.test."), &f);
    tokio::time::advance(Duration::from_secs(61)).await;

    match cache.get(&q("gone.example.test.")) {
        Some(CacheHit::Stale(f)) => {
            assert_eq!(f.rcode, ResponseCode::NXDomain);
            assert_eq!(f.authority.len(), 1);
            assert_eq!(f.authority[0].record_type(), RecordType::SOA);
            assert_eq!(ttls(&f), vec![30]);
        }
        other => panic!("wanted a stale NXDOMAIN, got {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn servfail_is_not_stored() {
    let cache = Cache::new(100, 300);
    let mut f = answer("d.example.test.", 60);
    f.rcode = ResponseCode::ServFail;
    cache.put(&q("d.example.test."), &f);

    assert!(cache.get(&q("d.example.test.")).is_none());
}

#[tokio::test(start_paused = true)]
async fn reset_empties_the_cache() {
    let cache = Cache::new(100, 300);
    cache.put(&q("e.example.test."), &answer("e.example.test.", 60));
    cache.reset(100, 300);

    assert!(cache.get(&q("e.example.test.")).is_none());
}

#[test]
fn cache_defaults() {
    assert_eq!(
        CacheConfig::default(),
        CacheConfig {
            max_ttl: 120,
            size: 32_768
        }
    );
}

#[tokio::test(start_paused = true)]
async fn failed_mark_holds_for_the_refresh_window() {
    let cache = Cache::new(100, 300);
    assert_eq!(Cache::STALE_REFRESH, Duration::from_secs(30));
    assert!(!cache.refresh_held(&q("h.example.test.")));

    cache.mark_failed(&q("h.example.test."));
    assert!(cache.refresh_held(&q("H.Example.Test.")));
    assert!(!cache.refresh_held(&q("other.example.test.")));
    tokio::time::advance(Duration::from_secs(29)).await;
    assert!(cache.refresh_held(&q("h.example.test.")));
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(!cache.refresh_held(&q("h.example.test.")));
}

#[tokio::test(start_paused = true)]
async fn reset_clears_failed_marks() {
    let cache = Cache::new(100, 300);
    cache.mark_failed(&q("m.example.test."));
    cache.reset(100, 300);
    assert!(!cache.refresh_held(&q("m.example.test.")));
}
