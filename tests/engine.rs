use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};

use arc_swap::ArcSwap;
use async_trait::async_trait;
use hickory_proto::op::{Query, ResponseCode};
use hickory_proto::rr::rdata::A;
use hickory_proto::rr::{Name, RData, Record, RecordType};
use wayfinder::config::shared::{CacheConfig, ForwardZone, SharedConfig};
use wayfinder::dns::{
    Engine, ForwardError, Forwarded, Forwarder, PoolId, Resolution, SharedSnapshot, Snapshot, Step,
};
use wayfinder::overrides::Overrides;
use wayfinder::zone;

const ZONE: &str = "\
$TTL 300
@ IN SOA ns1.example.test. admin.example.test. 1 3600 600 86400 60
@ IN NS ns1.example.test.
ns1 IN A 192.0.2.1
www 120 IN A 192.0.2.10
v4only IN A 192.0.2.11
alias IN CNAME host.lab.
gone IN CNAME missing.example.test.
*.pages IN A 192.0.2.20
*.wcname IN CNAME www.example.test.
a.deep.tree IN A 192.0.2.30
sub IN NS ns.sub.example.test.
host.sub IN A 192.0.2.40
loopa IN CNAME loopb.example.test.
loopb IN CNAME loopa.example.test.
";

const OVERRIDES: &str = "\
192.0.2.5 pinned.example.test
10.0.0.5 box.example.test
0.0.0.0 blocked.example.test
";

fn n(s: &str) -> Name {
    Name::from_ascii(s).unwrap()
}

#[derive(Default)]
struct FakeForwarder {
    calls: Mutex<Vec<(PoolId, Name, RecordType)>>,
    fail: bool,
}

impl FakeForwarder {
    fn pools(&self) -> Vec<PoolId> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.0.clone())
            .collect()
    }
}

#[async_trait]
impl Forwarder for FakeForwarder {
    async fn forward(&self, pool: &PoolId, query: &Query) -> Result<Forwarded, ForwardError> {
        self.calls
            .lock()
            .unwrap()
            .push((pool.clone(), query.name().clone(), query.query_type()));
        if self.fail {
            return Err(ForwardError::Failed("boom".into()));
        }
        let ip = match pool {
            PoolId::Forward(_) => Ipv4Addr::new(198, 51, 100, 7),
            PoolId::Default => Ipv4Addr::new(203, 0, 113, 1),
        };
        Ok(Forwarded {
            rcode: ResponseCode::NoError,
            answers: vec![Record::from_rdata(
                query.name().clone(),
                30,
                RData::A(A(ip)),
            )],
            authority: vec![],
        })
    }
}

fn setup(fail: bool) -> (Engine, Arc<FakeForwarder>) {
    let z = zone::parse("example.test.", ZONE).unwrap();
    let shared = SharedConfig {
        forwards: vec![
            ForwardZone {
                name: n("lab"),
                upstreams: vec![],
            },
            ForwardZone {
                name: n("deep.lab"),
                upstreams: vec![],
            },
        ],
        default_upstreams: vec![],
        cache: CacheConfig::default(),
    };
    let snap = Snapshot {
        overrides: Overrides::parse(OVERRIDES).unwrap(),
        zones: [(z.origin.clone(), z)].into_iter().collect(),
        shared,
    };
    let shared: SharedSnapshot = Arc::new(ArcSwap::from_pointee(snap));
    let fake = Arc::new(FakeForwarder {
        fail,
        ..Default::default()
    });
    (Engine::new(shared, fake.clone()), fake)
}

async fn ask(name: &str, t: RecordType) -> (Resolution, Arc<FakeForwarder>) {
    let (e, f) = setup(false);
    let r = e.resolve(&Query::query(n(name), t)).await;
    (r, f)
}

fn a_ips(r: &Resolution) -> Vec<IpAddr> {
    r.answers
        .iter()
        .filter_map(|x| match &x.data {
            RData::A(a) => Some(IpAddr::V4(a.0)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn override_exact_match() {
    let (r, f) = ask("pinned.example.test.", RecordType::A).await;
    assert_eq!(r.rcode, ResponseCode::NoError);
    assert_eq!(a_ips(&r), vec![IpAddr::V4(Ipv4Addr::new(192, 0, 2, 5))]);
    assert_eq!(r.answers[0].ttl, 3600);
    assert!(r.authoritative);
    assert_eq!(r.step, Step::Override);
    assert!(f.pools().is_empty());
}

#[tokio::test]
async fn override_missing_type_is_nodata() {
    let (r, f) = ask("pinned.example.test.", RecordType::AAAA).await;
    assert_eq!(r.rcode, ResponseCode::NoError);
    assert!(r.answers.is_empty());
    assert_eq!(r.step, Step::Override);
    assert!(f.pools().is_empty());
}

#[tokio::test]
async fn override_ptr() {
    let (r, f) = ask("5.0.0.10.in-addr.arpa.", RecordType::PTR).await;
    assert_eq!(r.step, Step::Override);
    assert_eq!(r.answers.len(), 1);
    match &r.answers[0].data {
        RData::PTR(p) => assert_eq!(p.0, n("box.example.test.")),
        other => panic!("{other:?}"),
    }
    assert!(f.pools().is_empty());

    let (r, f) = ask("0.0.0.0.in-addr.arpa.", RecordType::PTR).await;
    assert_eq!(r.step, Step::Default);
    assert_eq!(f.pools(), vec![PoolId::Default]);
}

#[tokio::test]
async fn zone_record_present_answers() {
    let (r, f) = ask("www.example.test.", RecordType::A).await;
    assert_eq!(r.step, Step::Zone);
    assert!(r.authoritative);
    assert_eq!(a_ips(&r), vec![IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10))]);
    assert_eq!(r.answers[0].ttl, 120);
    assert!(f.pools().is_empty());

    let (r, _) = ask("v4only.example.test.", RecordType::A).await;
    assert_eq!(r.answers[0].ttl, 300, "SOA default TTL");
}

#[tokio::test]
async fn zone_missing_type_falls_through() {
    let (r, f) = ask("v4only.example.test.", RecordType::AAAA).await;
    assert_eq!(f.pools(), vec![PoolId::Default]);
    assert_eq!(r.step, Step::Default);
    assert!(!r.authoritative);
}

#[tokio::test]
async fn zone_absent_name_falls_through() {
    let (r, f) = ask("nothing.example.test.", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Default]);
    assert_eq!(a_ips(&r), vec![IpAddr::V4(Ipv4Addr::new(203, 0, 113, 1))]);
}

#[tokio::test]
async fn empty_non_terminal_falls_through() {
    let (_, f) = ask("tree.example.test.", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Default]);
    let (_, f) = ask("deep.tree.example.test.", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Default]);
    // the leaf itself answers
    let (r, f) = ask("a.deep.tree.example.test.", RecordType::A).await;
    assert_eq!(r.step, Step::Zone);
    assert!(f.pools().is_empty());
}

#[tokio::test]
async fn below_ns_delegation_falls_through() {
    let (_, f) = ask("host.sub.example.test.", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Default]);
}

#[tokio::test]
async fn wildcard_answers() {
    let (r, f) = ask("foo.pages.example.test.", RecordType::A).await;
    assert_eq!(r.step, Step::Zone);
    assert_eq!(a_ips(&r), vec![IpAddr::V4(Ipv4Addr::new(192, 0, 2, 20))]);
    assert_eq!(r.answers[0].name, n("foo.pages.example.test."));
    assert!(f.pools().is_empty());

    // wildcard with a missing type falls through
    let (_, f) = ask("foo.pages.example.test.", RecordType::AAAA).await;
    assert_eq!(f.pools(), vec![PoolId::Default]);

    // an existing closer name blocks the wildcard
    let (_, f) = ask("x.deep.tree.example.test.", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Default]);
}

#[tokio::test]
async fn wildcard_cname_chases() {
    let (r, f) = ask("q.wcname.example.test.", RecordType::A).await;
    assert_eq!(r.answers.len(), 2);
    assert_eq!(r.answers[0].name, n("q.wcname.example.test."));
    assert!(matches!(r.answers[0].data, RData::CNAME(_)));
    assert_eq!(a_ips(&r), vec![IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10))]);
    assert!(f.pools().is_empty());
}

#[tokio::test]
async fn cname_chases_into_forward_zone() {
    let (r, f) = ask("alias.example.test.", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Forward(n("lab"))]);
    assert_eq!(r.answers.len(), 2);
    match &r.answers[0].data {
        RData::CNAME(c) => assert_eq!(c.0, n("host.lab.")),
        other => panic!("{other:?}"),
    }
    assert_eq!(a_ips(&r), vec![IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7))]);
    assert_eq!(r.rcode, ResponseCode::NoError);
    assert_eq!(r.step, Step::Forward(n("lab")));
    assert!(!r.authoritative);
}

#[tokio::test]
async fn cname_target_in_zone_without_records_falls_through() {
    let (r, f) = ask("gone.example.test.", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Default]);
    assert_eq!(r.answers.len(), 2);
    assert!(matches!(r.answers[0].data, RData::CNAME(_)));
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls[0].1, n("missing.example.test."));
}

#[tokio::test]
async fn cname_query_returns_cname_without_chasing() {
    let (r, f) = ask("alias.example.test.", RecordType::CNAME).await;
    assert_eq!(r.answers.len(), 1);
    assert!(f.pools().is_empty());
}

#[tokio::test]
async fn longest_forward_suffix_wins() {
    let (_, f) = ask("x.deep.lab.", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Forward(n("deep.lab"))]);
    let (_, f) = ask("x.other.lab.", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Forward(n("lab"))]);
    let (_, f) = ask("lab.", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Forward(n("lab"))]);
    let (_, f) = ask("notlab.", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Default]);
}

#[tokio::test]
async fn case_and_trailing_dot_insensitive() {
    let (r, _) = ask("PINNED.Example.TEST", RecordType::A).await;
    assert_eq!(r.step, Step::Override);
    let (r, _) = ask("WWW.example.test", RecordType::A).await;
    assert_eq!(r.step, Step::Zone);
    let (r, _) = ask("Foo.Pages.Example.Test.", RecordType::A).await;
    assert_eq!(r.step, Step::Zone);
    let (_, f) = ask("X.DEEP.LAB", RecordType::A).await;
    assert_eq!(f.pools(), vec![PoolId::Forward(n("deep.lab"))]);
    let (r, _) = ask("5.0.0.10.IN-ADDR.ARPA", RecordType::PTR).await;
    assert_eq!(r.step, Step::Override);
}

#[tokio::test]
async fn cname_loop_stops() {
    let (r, f) = ask("loopa.example.test.", RecordType::A).await;
    assert_eq!(r.rcode, ResponseCode::ServFail);
    assert!(f.pools().is_empty());
}

#[tokio::test]
async fn forwarder_error_is_servfail() {
    let (e, _) = setup(true);
    let r = e
        .resolve(&Query::query(n("x.other.test."), RecordType::A))
        .await;
    assert_eq!(r.rcode, ResponseCode::ServFail);
    assert!(r.answers.is_empty());
}

#[tokio::test]
async fn snapshot_swap_is_seen() {
    let shared: SharedSnapshot = Arc::new(ArcSwap::from_pointee(Snapshot {
        overrides: Overrides::default(),
        zones: Default::default(),
        shared: SharedConfig {
            forwards: vec![],
            default_upstreams: vec![],
            cache: CacheConfig::default(),
        },
    }));
    let fake = Arc::new(FakeForwarder::default());
    let e = Engine::new(shared.clone(), fake.clone());
    let q = Query::query(n("pinned.example.test."), RecordType::A);
    assert_eq!(e.resolve(&q).await.step, Step::Default);
    let (full, _) = setup(false);
    drop(full);
    shared.store(Arc::new(Snapshot {
        overrides: Overrides::parse(OVERRIDES).unwrap(),
        zones: Default::default(),
        shared: SharedConfig {
            forwards: vec![],
            default_upstreams: vec![],
            cache: CacheConfig::default(),
        },
    }));
    assert_eq!(e.resolve(&q).await.step, Step::Override);
}
