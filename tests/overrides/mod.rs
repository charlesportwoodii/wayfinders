use wayfinder::overrides::Overrides;
use wayfinder::validate::{Severity, Validator};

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
            let issues = Validator::overrides(&o);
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
    assert!(Validator::overrides(&o).is_empty());
}

#[test]
fn empty_overrides_is_empty() {
    assert!(Overrides::parse("# nothing\n\n").unwrap().is_empty());
}
