use hickory_proto::rr::Name;
use wayfinder::errors::NameError;
use wayfinder::http::ui::NameInput;

fn origin() -> Name {
    Name::from_ascii("example.test.").unwrap()
}

#[test]
fn normalize_name_forms() {
    let o = origin();
    let ok = |s: &str| NameInput::normalize(s, &o).unwrap().to_ascii();
    assert_eq!(ok("www"), "www.example.test.");
    assert_eq!(ok("www.example.test"), "www.example.test.");
    assert_eq!(ok("www.example.test."), "www.example.test.");
    assert_eq!(ok("@"), "example.test.");
    assert_eq!(ok("example.test"), "example.test.");
    assert_eq!(ok("*.pages"), "*.pages.example.test.");
    assert_eq!(ok("WWW"), "www.example.test.");
    // A label that only ends with the same letters is not the origin.
    assert_eq!(ok("wwwexample.test"), "wwwexample.test.example.test.");
    assert!(matches!(
        NameInput::normalize("www.other.test.", &o),
        Err(NameError::OutsideZone(_))
    ));
    assert!(matches!(
        NameInput::normalize("", &o),
        Err(NameError::Empty)
    ));
    assert!(matches!(
        NameInput::normalize("a b", &o),
        Err(NameError::Invalid(_))
    ));
}

#[test]
fn record_target_forms() {
    let o = origin();
    let ok = |s: &str| NameInput::record_target(s, &o).unwrap().to_ascii();
    assert_eq!(ok("eth0.if.gitlab.lexa"), "eth0.if.gitlab.lexa.");
    assert_eq!(ok("host"), "host.example.test.");
    assert_eq!(ok("HOST"), "host.example.test.");
    assert_eq!(ok("@"), "example.test.");
    assert_eq!(ok("mail.example.test."), "mail.example.test.");
    assert_eq!(ok("mail.example.test"), "mail.example.test.");
    assert_eq!(ok("a.lab"), "a.lab.");
    assert!(matches!(
        NameInput::record_target("a b", &o),
        Err(NameError::Invalid(_))
    ));
    assert!(matches!(
        NameInput::record_target("", &o),
        Err(NameError::Empty)
    ));
}
