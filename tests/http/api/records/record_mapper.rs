use hickory_proto::rr::{Name, RData};
use wayfinder::errors::ApiError;
use wayfinder::http::api::records::{RecordInput, RecordMapper, SrvData};
use wayfinder::overrides::Overrides;
use wayfinder::zone::Zone;

const FIXTURE: &str = include_str!("../../../fixtures/zones/example.test.db");

fn zone() -> Zone {
    Zone::parse("example.test.", FIXTURE).unwrap()
}

fn origin() -> Name {
    Name::from_ascii("example.test.").unwrap()
}

fn input(name: &str, kind: &str, content: &str) -> RecordInput {
    RecordInput {
        name: Some(name.into()),
        kind: Some(kind.into()),
        content: Some(content.into()),
        ..RecordInput::default()
    }
}

#[test]
fn zone_records_get_cloudflare_shapes() {
    let all = RecordMapper::from_zone(&zone());
    let www = all
        .iter()
        .find(|r| r.name == "www.example.test" && r.kind == "A")
        .unwrap();
    assert_eq!(www.ttl, 600);
    assert_eq!(www.comment.as_deref(), Some("web front"));
    assert_eq!(www.id.len(), 16);
    let mx = all.iter().find(|r| r.kind == "MX").unwrap();
    assert!(mx.priority.is_some());
    assert!(!mx.content.ends_with('.'));
    let srv = all.iter().find(|r| r.kind == "SRV").unwrap();
    let d = srv.data.as_ref().unwrap();
    assert!(d.port > 0 && !d.target.ends_with('.'));
    assert!(all.iter().all(|r| !r.name.ends_with('.')));
}

#[test]
fn records_without_ttl_show_ttl_1() {
    let all = RecordMapper::from_zone(&zone());
    let defaulted = zone().records.iter().filter(|r| r.ttl.is_none()).count();
    assert!(defaulted > 0);
    assert_eq!(
        all.iter().filter(|r| r.ttl == 1 && !r.read_only).count(),
        defaulted
    );
}

#[test]
fn raw_records_are_read_only() {
    let all = RecordMapper::from_zone(&zone());
    let raw: Vec<_> = all.iter().filter(|r| r.read_only).collect();
    assert_eq!(raw.len(), 1);
    assert_eq!(raw[0].kind, "CAA");
    let json = serde_json::to_value(raw[0]).unwrap();
    assert_eq!(json["read_only"], true);
    let editable = serde_json::to_value(all.iter().find(|r| !r.read_only).unwrap()).unwrap();
    assert!(editable.get("read_only").is_none());
    assert!(editable.get("type").is_some());
}

#[test]
fn relative_full_and_at_names_become_fqdn() {
    let o = origin();
    for (given, want) in [
        ("host", "host.example.test."),
        ("host.example.test", "host.example.test."),
        ("HOST.example.test.", "host.example.test."),
        ("@", "example.test."),
        ("a.b", "a.b.example.test."),
    ] {
        let r =
            RecordMapper::to_zone_record(&input(given, "A", "192.0.2.10"), &o, "/posts/0").unwrap();
        assert_eq!(r.name.to_ascii(), want, "{given}");
    }
    let outside = RecordMapper::to_zone_record(
        &input("host.example.net.", "A", "192.0.2.10"),
        &o,
        "/posts/0",
    );
    assert!(outside.is_err());
}

#[test]
fn ttl_1_maps_to_zone_default() {
    let o = origin();
    let mut i = input("host", "A", "192.0.2.10");
    i.ttl = Some(1);
    assert_eq!(RecordMapper::to_zone_record(&i, &o, "").unwrap().ttl, None);
    i.ttl = None;
    assert_eq!(RecordMapper::to_zone_record(&i, &o, "").unwrap().ttl, None);
    i.ttl = Some(300);
    assert_eq!(
        RecordMapper::to_zone_record(&i, &o, "").unwrap().ttl,
        Some(300)
    );
}

#[test]
fn mx_uses_priority_and_srv_uses_data() {
    let o = origin();
    let mut mx = input("@", "MX", "mail.example.net");
    let err = RecordMapper::to_zone_record(&mx, &o, "/posts/2").unwrap_err();
    let ApiError::Invalid(list) = err else {
        panic!("expected a validation error")
    };
    assert_eq!(
        list[0].source.as_ref().unwrap().pointer,
        "/posts/2/priority"
    );
    mx.priority = Some(10);
    let r = RecordMapper::to_zone_record(&mx, &o, "").unwrap();
    let RData::MX(m) = &r.data else { panic!() };
    assert_eq!(m.preference, 10);
    assert_eq!(m.exchange.to_ascii(), "mail.example.net.");
    let mut srv = input("_sip._tcp", "SRV", "");
    srv.content = None;
    srv.data = Some(SrvData {
        priority: 10,
        weight: 5,
        port: 5060,
        target: "sip".into(),
    });
    let r = RecordMapper::to_zone_record(&srv, &o, "").unwrap();
    let back = RecordMapper::from_zone_record(&r);
    assert_eq!(back.data.as_ref().unwrap().target, "sip.example.test");
    assert_eq!(back.data.as_ref().unwrap().port, 5060);
}

#[test]
fn bad_content_names_its_field() {
    let err = RecordMapper::to_zone_record(&input("host", "A", "not-an-ip"), &origin(), "/puts/1")
        .unwrap_err();
    assert_eq!(err.code(), 1001);
    let ApiError::Invalid(list) = err else {
        panic!()
    };
    assert_eq!(list[0].source.as_ref().unwrap().pointer, "/puts/1/content");
    let err = RecordMapper::to_zone_record(&input("host", "PTR", "x"), &origin(), "").unwrap_err();
    assert_eq!(err.code(), 1001);
}

#[test]
fn override_line_with_two_names_gives_two_records() {
    let o = Overrides::parse(
        "192.0.2.5 nas.example.test files.example.test # rack\n2001:db8::5 nas.example.test\n",
    )
    .unwrap();
    let all = RecordMapper::from_overrides(&o);
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].name, "nas.example.test");
    assert_eq!(all[0].kind, "A");
    assert_eq!(all[1].name, "files.example.test");
    assert_eq!(all[1].comment.as_deref(), Some("rack"));
    assert_eq!(all[2].kind, "AAAA");
    assert_ne!(all[0].id, all[2].id);
    assert!(all.iter().all(|r| r.ttl == 3600));
}

#[test]
fn override_input_is_checked() {
    let ok =
        RecordMapper::to_override(&input("Agent.Example.Test.", "A", "192.0.2.50"), "").unwrap();
    assert_eq!(ok.name, "agent.example.test");
    let mut no_type = input("agent.example.test", "", "2001:db8::1");
    no_type.kind = None;
    assert_eq!(
        RecordMapper::to_override(&no_type, "").unwrap().kind,
        "AAAA"
    );
    assert_eq!(
        RecordMapper::to_override(&input("agent.example.test", "AAAA", "192.0.2.50"), "")
            .unwrap()
            .kind,
        "A"
    );
    assert!(
        RecordMapper::to_override(&input("agent.example.test", "MX", "192.0.2.50"), "").is_err()
    );
    assert!(RecordMapper::to_override(&input("bad name", "A", "192.0.2.50"), "").is_err());
    let mut hash = input("agent.example.test", "A", "192.0.2.50");
    hash.comment = Some("a # b".into());
    assert!(RecordMapper::to_override(&hash, "").is_err());
}
