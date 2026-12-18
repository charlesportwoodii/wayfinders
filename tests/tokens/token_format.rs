use wayfinder::tokens::TokenFormat;

#[test]
fn parse_refuses_empty_and_malformed() {
    let id = "A".repeat(8);
    let secret = "b".repeat(32);
    assert!(TokenFormat::parse("").is_none());
    assert!(TokenFormat::parse("wf_").is_none());
    assert!(TokenFormat::parse(&format!("wf_{id}")).is_none());
    assert!(TokenFormat::parse(&format!("wf_{}_{secret}", "A".repeat(7))).is_none());
    assert!(TokenFormat::parse(&format!("wf_{id}_{}", "b".repeat(31))).is_none());
    assert!(TokenFormat::parse(&format!("wf_{id}_{}_c", "b".repeat(30))).is_none());
    assert!(TokenFormat::parse(&format!("wf_{id}_{}-", "b".repeat(31))).is_none());
    assert!(TokenFormat::parse(&format!("bvc_{id}_{secret}")).is_none());
    assert_eq!(
        TokenFormat::parse(&format!("wf_{id}_{secret}")),
        Some((id.as_str(), secret.as_str()))
    );
}

#[test]
fn minted_token_parses_and_matches_its_hash() {
    let (id, secret) = TokenFormat::mint().expect("random source");
    let token = TokenFormat::compose(&id, &secret);
    assert!(token.starts_with("wf_"));
    let (pid, psecret) = TokenFormat::parse(&token).expect("minted token parses");
    assert_eq!(pid, id);
    let hash = TokenFormat::hash(psecret);
    assert_eq!(hash.len(), 64);
    assert!(
        hash.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    assert!(TokenFormat::matches(&hash, psecret));
    assert!(!TokenFormat::matches(&hash, &"x".repeat(32)));
    let (other, _) = TokenFormat::mint().expect("random source");
    assert_ne!(other, id);
}

#[test]
fn hash_is_sha256_hex() {
    assert_eq!(
        TokenFormat::hash("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}
