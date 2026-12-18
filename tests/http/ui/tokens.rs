use crate::support;

use support::ui_harness::UiHarness as Fixture;
use wayfinder::tokens::{StoredToken, TokenFormat};

async fn start() -> Fixture {
    Fixture::start_plain().await
}

/// The `wf_` token shown on a page, if any.
fn token_in(page: &str) -> Option<String> {
    let at = page.find("wf_")?;
    let tail = &page[at..];
    let len = TokenFormat::PREFIX.len() + TokenFormat::ID_LEN + 1 + TokenFormat::SECRET_LEN;
    let t = tail.get(..len)?;
    TokenFormat::parse(t).map(|_| t.to_string())
}

async fn stored(f: &Fixture) -> Vec<(String, StoredToken)> {
    f.client
        .list("wf/tokens/", None)
        .await
        .unwrap()
        .entries
        .into_iter()
        .map(|e| {
            let id = e.key.trim_start_matches("wf/tokens/").to_string();
            (id, serde_json::from_slice(&e.value).unwrap())
        })
        .collect()
}

async fn mint(f: &Fixture, fields: &[(&str, &str)]) -> reqwest::Response {
    let mut all = vec![("action", "mint")];
    all.extend_from_slice(fields);
    f.post("/tokens", &all).await
}

#[tokio::test]
async fn mint_shows_secret_once() {
    let f = start().await;
    let resp = mint(
        &f,
        &[
            ("name", "ci-agent"),
            ("overrides", "write"),
            ("zones", "none"),
        ],
    )
    .await;
    assert_eq!(resp.status(), 200);
    let page = resp.text().await.unwrap();
    let token = token_in(&page).expect("the new token is shown");
    let (id, secret) = TokenFormat::parse(&token).unwrap();
    let all = stored(&f).await;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].0, id);
    assert_eq!(all[0].1.name, "ci-agent");
    assert_eq!(all[0].1.scopes, vec!["overrides:write"]);
    assert_eq!(all[0].1.hash, TokenFormat::hash(secret));
    let list = f.page("/tokens").await;
    assert!(
        list.contains("ci-agent") && list.contains("overrides:write"),
        "{list}"
    );
    assert!(list.contains(id));
    assert!(token_in(&list).is_none(), "the secret is shown only once");
    assert!(!list.contains(secret));
}

#[tokio::test]
async fn mint_with_listed_zones_stores_zone_scopes() {
    let f = start().await;
    let zone = wayfinder::zone::Zone::parse(
        "example.test.",
        "$TTL 300\n@ IN SOA ns1.example.test. admin.example.test. 1 3600 600 86400 60\n@ IN NS ns1.example.test.\n",
    )
    .unwrap();
    f.seed(zone).await;
    let fields = |only: &'static str| {
        [
            ("name", "lab-bot"),
            ("overrides", "none"),
            ("zones", "write"),
            ("only", only),
        ]
    };
    let t = std::time::Instant::now();
    loop {
        let resp = mint(&f, &fields("Example.Test.")).await;
        if resp.status() == 200 {
            break;
        }
        assert!(
            t.elapsed() < std::time::Duration::from_secs(10),
            "zone never synced"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let all = stored(&f).await;
    assert_eq!(all[0].1.scopes, vec!["zones:write:example.test"]);
    let resp = mint(&f, &fields("example.test, lab.example.net")).await;
    assert_eq!(resp.status(), 422);
    assert!(
        resp.text()
            .await
            .unwrap()
            .contains("No zone named lab.example.net")
    );
    assert_eq!(stored(&f).await.len(), 1);
}

#[tokio::test]
async fn mint_refuses_no_scope_or_bad_zone() {
    let f = start().await;
    let resp = mint(
        &f,
        &[("name", "x"), ("overrides", "none"), ("zones", "none")],
    )
    .await;
    assert_eq!(resp.status(), 422);
    let resp = mint(
        &f,
        &[
            ("name", "x"),
            ("overrides", "none"),
            ("zones", "read"),
            ("only", "not!valid"),
        ],
    )
    .await;
    assert_eq!(resp.status(), 422);
    let resp = mint(
        &f,
        &[("name", " "), ("overrides", "read"), ("zones", "none")],
    )
    .await;
    assert_eq!(resp.status(), 422);
    let resp = mint(
        &f,
        &[
            ("name", "x"),
            ("overrides", "read"),
            ("zones", "none"),
            ("only", "example.test"),
        ],
    )
    .await;
    assert_eq!(resp.status(), 422);
    assert!(stored(&f).await.is_empty());
}

#[tokio::test]
async fn revoke_asks_confirm_then_removes() {
    let f = start().await;
    mint(
        &f,
        &[("name", "old"), ("overrides", "read"), ("zones", "none")],
    )
    .await;
    let id = stored(&f).await[0].0.clone();
    let resp = f
        .post("/tokens", &[("action", "revoke"), ("id", &id)])
        .await;
    assert_eq!(resp.status(), 200);
    let page = resp.text().await.unwrap();
    assert!(page.contains("name=\"confirm\" value=\"yes\""), "{page}");
    assert_eq!(stored(&f).await.len(), 1);
    let resp = f
        .post(
            "/tokens",
            &[("action", "revoke"), ("id", &id), ("confirm", "yes")],
        )
        .await;
    assert_eq!(resp.status(), 303);
    assert!(stored(&f).await.is_empty());
}

#[tokio::test]
async fn rotate_shows_new_secret() {
    let f = start().await;
    mint(
        &f,
        &[("name", "bot"), ("overrides", "write"), ("zones", "none")],
    )
    .await;
    let old = stored(&f).await[0].0.clone();
    let resp = f
        .post("/tokens", &[("action", "rotate"), ("id", &old)])
        .await;
    assert_eq!(resp.status(), 200);
    let token = token_in(&resp.text().await.unwrap()).expect("new token shown");
    let (new_id, _) = TokenFormat::parse(&token).unwrap();
    assert_ne!(new_id, old);
    let all = stored(&f).await;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].0, new_id);
    assert_eq!(all[0].1.name, "bot");
}

#[tokio::test]
async fn token_routes_need_session_and_csrf() {
    let f = start().await;
    let resp = f.get_as("/tokens", None).send().await.unwrap();
    assert_eq!(resp.status(), 303);
    let resp = f
        .post_as(
            "/tokens",
            Some(&f.cookie),
            "csrf=wrong&action=mint&name=x&overrides=read&zones=none".into(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 403);
    assert!(stored(&f).await.is_empty());
}

#[tokio::test]
async fn token_page_shows_newest_last_used_across_nodes() {
    let f = start().await;
    mint(
        &f,
        &[("name", "bot"), ("overrides", "read"), ("zones", "none")],
    )
    .await;
    let id = stored(&f).await[0].0.clone();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let beat = serde_json::json!({"at": now, "applied_index": 1, "token_last_used": {id.clone(): now - 180_000}});
    assert!(
        f.client
            .cas_put("wf/nodes/node-b", beat.to_string().as_bytes(), 0, 0)
            .await
            .unwrap()
    );
    let page = f.page("/tokens").await;
    assert!(page.contains("3m ago"), "{page}");
}
