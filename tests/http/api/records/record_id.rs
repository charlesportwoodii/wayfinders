use wayfinder::http::api::records::{DnsRecord, RecordId};

fn rec(name: &str, content: &str) -> DnsRecord {
    DnsRecord {
        id: String::new(),
        name: name.into(),
        kind: "A".into(),
        content: content.into(),
        ttl: 300,
        comment: None,
        priority: None,
        data: None,
        read_only: false,
    }
}

#[test]
fn id_is_stable_for_same_record_and_changes_with_content() {
    let a = RecordId::of(&rec("host.example.test", "192.0.2.10"));
    assert_eq!(a, RecordId::of(&rec("host.example.test", "192.0.2.10")));
    assert_eq!(a.len(), 16);
    assert!(
        a.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_ne!(a, RecordId::of(&rec("host.example.test", "192.0.2.11")));
    let mut other_ttl = rec("host.example.test", "192.0.2.10");
    other_ttl.ttl = 60;
    other_ttl.comment = Some("note".into());
    assert_eq!(a, RecordId::of(&other_ttl));
}

#[test]
fn id_ignores_name_case() {
    assert_eq!(
        RecordId::of(&rec("Host.Example.Test", "192.0.2.10")),
        RecordId::of(&rec("host.example.test", "192.0.2.10"))
    );
}
