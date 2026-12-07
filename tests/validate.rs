use std::net::Ipv4Addr;
use std::str::FromStr;

use hickory_proto::rr::rdata::{A, CNAME, SRV, TXT};
use hickory_proto::rr::{Name, RData};
use wayfinder::config::shared::{CacheConfig, Protocol, SharedConfig, Upstream};
use wayfinder::overrides::Overrides;
use wayfinder::validate::{self, Severity};
use wayfinder::zone::{RawRecord, SoaFields, Zone, ZoneRecord};

fn n(s: &str) -> Name {
    Name::from_ascii(s).unwrap()
}

fn zone_with(records: Vec<(&str, RData)>) -> Zone {
    Zone {
        origin: n("example.test."),
        soa: SoaFields {
            mname: n("ns1.example.test."),
            rname: n("admin.example.test."),
            serial: 1,
            refresh: 3600,
            retry: 600,
            expire: 86400,
            minimum: 300,
            ttl: 300,
        },
        records: records
            .into_iter()
            .map(|(name, data)| ZoneRecord {
                name: n(name),
                ttl: None,
                data,
                note: None,
            })
            .collect(),
        raw: vec![],
    }
}

fn cname(t: &str) -> RData {
    RData::CNAME(CNAME(n(t)))
}

fn a(ip: &str) -> RData {
    RData::A(A(Ipv4Addr::from_str(ip).unwrap()))
}

#[test]
fn two_cnames_same_name_is_error() {
    let z = zone_with(vec![
        ("coredns.example.test.", cname("ns1.example.test.")),
        ("coredns.example.test.", cname("ns2.example.test.")),
    ]);
    let issues = validate::zone(&z);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].severity, Severity::Error);
    assert_eq!(issues[0].name, Some(n("coredns.example.test.")));
    assert!(
        issues[0].message.contains("more than one CNAME"),
        "{}",
        issues[0].message
    );
}

#[test]
fn cname_with_other_data_is_error() {
    let z = zone_with(vec![
        ("www.example.test.", cname("host.example.test.")),
        ("www.example.test.", a("192.0.2.1")),
    ]);
    let issues = validate::zone(&z);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].severity, Severity::Error);
    assert!(
        issues[0].message.contains("other data"),
        "{}",
        issues[0].message
    );
}

#[test]
fn cname_with_raw_record_at_same_name_is_error() {
    let mut z = zone_with(vec![("www.example.test.", cname("host.example.test."))]);
    z.raw.push(RawRecord {
        name: n("www.example.test."),
        text: "www.example.test. IN CAA 0 issue \"ca.example.net\"".to_string(),
    });
    let issues = validate::zone(&z);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].severity, Severity::Error);
    assert!(
        issues[0].message.contains("other data"),
        "{}",
        issues[0].message
    );
}

#[test]
fn good_zone_has_no_issues() {
    let z = zone_with(vec![
        ("www.example.test.", a("192.0.2.1")),
        ("alias.example.test.", cname("www.example.test.")),
    ]);
    assert!(validate::zone(&z).is_empty());
}

#[test]
fn bad_srv_fields_is_error() {
    let z = zone_with(vec![(
        "_sip._tcp.example.test.",
        RData::SRV(SRV::new(10, 5, 0, n("sip.example.test."))),
    )]);
    let issues = validate::zone(&z);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].severity, Severity::Error);
    assert!(issues[0].message.contains("port"), "{}", issues[0].message);
}

#[test]
#[allow(deprecated)]
fn txt_segment_over_255_is_error() {
    let long = "x".repeat(256);
    let z = zone_with(vec![("t.example.test.", RData::TXT(TXT::new(vec![long])))]);
    let issues = validate::zone(&z);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].severity, Severity::Error);
    assert!(issues[0].message.contains("255"), "{}", issues[0].message);
}

#[test]
#[allow(deprecated)]
fn txt_segment_of_255_is_fine() {
    let ok = "x".repeat(255);
    let z = zone_with(vec![("t.example.test.", RData::TXT(TXT::new(vec![ok])))]);
    assert!(validate::zone(&z).is_empty());
}

#[test]
fn override_bad_ip_is_error() {
    let r = Overrides::parse("300.1.1.1 host.example.test\n");
    let e = r.expect_err("bad IP must fail").to_string();
    assert!(e.contains("300.1.1.1"), "{e}");
    assert!(e.contains("line 1"), "{e}");
}

#[test]
fn override_bad_name_is_error() {
    let o = Overrides::parse("192.0.2.1 bad_host!.example.test\n");
    match o {
        Err(e) => assert!(e.to_string().contains("bad_host!"), "{e}"),
        Ok(o) => {
            let issues = validate::overrides(&o);
            assert!(issues.iter().any(|i| i.severity == Severity::Error));
        }
    }
}

#[test]
fn override_line_without_name_is_error() {
    assert!(Overrides::parse("192.0.2.1\n").is_err());
}

#[test]
fn override_round_trip_keeps_notes() {
    let text = "\
# Fixed hosts
192.0.2.10 printer.example.test printer  # office printer
0.0.0.0 ads.example.test
2001:db8::1 v6.example.test # v6 only
";
    let o = Overrides::parse(text).unwrap();
    assert_eq!(o.entries.len(), 3);
    assert_eq!(o.entries[0].names.len(), 2);
    assert_eq!(o.entries[0].note.as_deref(), Some("office printer"));
    assert_eq!(o.entries[1].note, None);
    assert_eq!(o.entries[2].note.as_deref(), Some("v6 only"));
    assert!(!o.is_empty());
    let again = Overrides::parse(&o.to_text()).unwrap();
    assert_eq!(o, again);
    assert!(o.to_text().contains("# office printer"));
    assert!(validate::overrides(&o).is_empty());
}

#[test]
fn empty_overrides_is_empty() {
    assert!(Overrides::parse("# nothing\n\n").unwrap().is_empty());
}

fn up(protocol: Protocol, tls_name: Option<&str>) -> Upstream {
    Upstream {
        addr: "198.51.100.1:853".parse().unwrap(),
        protocol,
        tls_name: tls_name.map(String::from),
    }
}

fn shared(default_upstreams: Vec<Upstream>) -> SharedConfig {
    SharedConfig {
        forwards: vec![],
        default_upstreams,
        cache: CacheConfig::default(),
    }
}

#[test]
fn tls_upstream_without_name_is_warning() {
    let issues = validate::shared(&shared(vec![up(Protocol::Tls, None)]));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].severity, Severity::Warning);
    assert!(
        issues[0].message.contains("server name"),
        "{}",
        issues[0].message
    );
}

#[test]
fn tls_upstream_with_name_is_clean() {
    let issues = validate::shared(&shared(vec![up(Protocol::Tls, Some("dns.example.test"))]));
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn empty_default_upstreams_is_error() {
    let issues = validate::shared(&shared(vec![]));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].severity, Severity::Error);
    assert!(
        issues[0].message.contains("default"),
        "{}",
        issues[0].message
    );
}
