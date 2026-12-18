use crate::support;

use support::fake_consul::FakeConsul;
use wayfinder::consul::Client;
use wayfinder::tokens::{Scope, ScopeSet, StoredToken, TokenFormat, TokenWriter};

const PREFIX: &str = "wf/";

fn scopes(list: &[&str]) -> ScopeSet {
    ScopeSet::new(list.iter().map(|s| Scope::parse(s).unwrap()).collect())
}

async fn stored(client: &Client, id: &str) -> Option<(StoredToken, u64)> {
    client
        .get(&format!("{PREFIX}tokens/{id}"))
        .await
        .unwrap()
        .map(|e| (serde_json::from_slice(&e.value).unwrap(), e.modify_index))
}

#[tokio::test]
async fn mint_writes_hash_not_secret() {
    let fake = FakeConsul::start().await;
    let client = Client::new(fake.url(), None);
    let writer = TokenWriter::new(client.clone(), PREFIX.into());
    let minted = writer
        .mint(
            "ci-agent",
            &scopes(&["overrides:write", "zones:read:example.test"]),
        )
        .await
        .unwrap();
    let (id, secret) = TokenFormat::parse(&minted.token).expect("minted token parses");
    assert_eq!(id, minted.id);
    let raw = client
        .get(&format!("{PREFIX}tokens/{id}"))
        .await
        .unwrap()
        .unwrap();
    assert!(!String::from_utf8_lossy(&raw.value).contains(secret));
    let (s, _) = stored(&client, id).await.unwrap();
    assert_eq!(s.name, "ci-agent");
    assert_eq!(s.hash, TokenFormat::hash(secret));
    assert_eq!(s.scopes, vec!["overrides:write", "zones:read:example.test"]);
    assert!(s.created_at > 0);
}

#[tokio::test]
async fn mint_refuses_an_empty_name_or_no_scopes() {
    let fake = FakeConsul::start().await;
    let writer = TokenWriter::new(Client::new(fake.url(), None), PREFIX.into());
    assert!(writer.mint("  ", &scopes(&["zones:read"])).await.is_err());
    assert!(writer.mint("bot", &scopes(&[])).await.is_err());
}

#[tokio::test]
async fn revoke_unknown_id_returns_false() {
    let fake = FakeConsul::start().await;
    let client = Client::new(fake.url(), None);
    let writer = TokenWriter::new(client.clone(), PREFIX.into());
    assert!(!writer.revoke("ZZZZZZZZ").await.unwrap());
    let minted = writer.mint("bot", &scopes(&["zones:read"])).await.unwrap();
    assert!(writer.revoke(&minted.id).await.unwrap());
    assert!(stored(&client, &minted.id).await.is_none());
}

#[tokio::test]
async fn rotate_keeps_name_and_scopes_and_retires_old_id() {
    let fake = FakeConsul::start().await;
    let client = Client::new(fake.url(), None);
    let writer = TokenWriter::new(client.clone(), PREFIX.into());
    let old = writer
        .mint("lab-bot", &scopes(&["zones:write:example.test"]))
        .await
        .unwrap();
    let new = writer.rotate(&old.id).await.unwrap();
    assert_ne!(new.id, old.id);
    assert_ne!(new.token, old.token);
    assert!(stored(&client, &old.id).await.is_none());
    let (s, _) = stored(&client, &new.id).await.unwrap();
    assert_eq!(s.name, "lab-bot");
    assert_eq!(s.scopes, vec!["zones:write:example.test"]);
    let (_, secret) = TokenFormat::parse(&new.token).unwrap();
    assert_eq!(s.hash, TokenFormat::hash(secret));
    assert!(writer.rotate("ZZZZZZZZ").await.is_err());
}
