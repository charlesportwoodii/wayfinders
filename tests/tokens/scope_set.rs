use hickory_proto::rr::Name;
use wayfinder::tokens::{Access, Scope, ScopeSet};

fn set(scopes: &[&str]) -> ScopeSet {
    ScopeSet::new(
        scopes
            .iter()
            .map(|s| Scope::parse(s).expect("scope parses"))
            .collect(),
    )
}

fn zone(n: &str) -> Name {
    Name::from_ascii(n).unwrap()
}

#[test]
fn unknown_scopes_do_not_parse() {
    for bad in [
        "",
        "zones",
        "zones:delete",
        "overrides:read:x",
        "zones:read:",
        "dns:read",
        "zones:read:bad name",
    ] {
        assert!(Scope::parse(bad).is_none(), "{bad} should not parse");
    }
}

#[test]
fn write_scope_includes_read() {
    let s = set(&["overrides:write"]);
    assert!(s.can_overrides(Access::Read));
    assert!(s.can_overrides(Access::Write));
    let r = set(&["overrides:read"]);
    assert!(r.can_overrides(Access::Read));
    assert!(!r.can_overrides(Access::Write));
    assert!(!r.any_zones());
}

#[test]
fn zone_scope_is_case_and_dot_insensitive() {
    let s = set(&["zones:write:Example.Test."]);
    assert!(s.can_zone(&zone("example.test"), Access::Read));
    assert!(s.can_zone(&zone("EXAMPLE.test."), Access::Write));
    assert!(s.any_zones());
    assert_eq!(
        Scope::parse("zones:write:Example.Test.").unwrap().to_text(),
        "zones:write:example.test"
    );
}

#[test]
fn zone_scope_does_not_grant_other_zones() {
    let s = set(&["zones:write:example.test"]);
    assert!(!s.can_zone(&zone("example.net"), Access::Read));
    assert!(!s.can_zone(&zone("sub.example.test"), Access::Read));
    assert!(!s.can_overrides(Access::Read));
}

#[test]
fn zones_write_allows_create_but_zone_write_does_not() {
    assert!(set(&["zones:write"]).can_all_zones(Access::Write));
    assert!(set(&["zones:write"]).can_zone(&zone("example.net"), Access::Write));
    assert!(!set(&["zones:write:example.test"]).can_all_zones(Access::Write));
    assert!(!set(&["zones:read"]).can_all_zones(Access::Write));
    assert!(set(&["zones:read"]).can_zone(&zone("example.net"), Access::Read));
}
