use wayfinder::http::api::IfMatch;

#[test]
fn if_match_accepts_quoted_and_weak_forms() {
    assert_eq!(IfMatch::parse("\"42\""), Some(42));
    assert_eq!(IfMatch::parse("W/\"42\""), Some(42));
    assert_eq!(IfMatch::parse("42"), Some(42));
    assert_eq!(IfMatch::parse("abc"), None);
}
