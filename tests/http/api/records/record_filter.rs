use wayfinder::http::api::records::{DnsRecord, RecordFilter};

fn rec(name: &str, kind: &str, content: &str) -> DnsRecord {
    DnsRecord {
        id: String::new(),
        name: name.into(),
        kind: kind.into(),
        content: content.into(),
        ttl: 1,
        comment: None,
        priority: None,
        data: None,
        read_only: false,
    }
}

#[test]
fn filters_match_type_and_name_in_any_case() {
    let r = rec("www.example.test", "A", "192.0.2.10");
    let f = |kind: Option<&str>, name: Option<&str>, content: Option<&str>| RecordFilter {
        kind: kind.map(Into::into),
        name: name.map(Into::into),
        content: content.map(Into::into),
    };
    assert!(f(None, None, None).keep(&r));
    assert!(f(Some("a"), Some("WWW.example.test."), Some("192.0.2.10")).keep(&r));
    assert!(!f(Some("AAAA"), None, None).keep(&r));
    assert!(!f(None, Some("www"), None).keep(&r));
    assert!(!f(None, None, Some("192.0.2.1")).keep(&r));
}
