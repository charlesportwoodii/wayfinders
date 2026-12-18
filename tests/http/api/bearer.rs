use crate::support;

use std::time::Duration;

use reqwest::header::AUTHORIZATION;
use serde_json::Value;
use support::api_harness::ApiHarness as Api;
use wayfinder::http::api::{Bearer, FailLimiter};
use wayfinder::tokens::TokenFormat;

#[tokio::test]
async fn no_token_is_401_code_1007() {
    let api = Api::start().await;
    let (status, body) = Api::call(api.get("/user/tokens/verify", None)).await;
    assert_eq!(status, 401);
    assert_eq!(Api::code(&body), 1007);
    assert_eq!(body["result"], Value::Null);
}

#[tokio::test]
async fn verify_returns_the_token_and_its_scopes() {
    let api = Api::start().await;
    let token = api
        .token(&["overrides:write", "zones:read:example.test"])
        .await;
    let (status, body) = Api::call(api.get("/user/tokens/verify", Some(&token))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["success"], Value::Bool(true));
    assert_eq!(body["result"]["status"], "active");
    assert_eq!(
        body["result"]["scopes"],
        serde_json::json!(["overrides:write", "zones:read:example.test"])
    );
    let (id, _) = TokenFormat::parse(&token).unwrap();
    assert!(api.tokens.last_used().contains_key(id));
}

#[tokio::test]
async fn lowercase_bearer_and_extra_spaces_still_parse() {
    assert_eq!(Bearer::token_of("bearer  wf_x "), Some("wf_x"));
    assert_eq!(Bearer::token_of("  BEARER\twf_x"), Some("wf_x"));
    assert_eq!(Bearer::token_of("Basic wf_x"), None);
    assert_eq!(Bearer::token_of("Bearer   "), None);
    assert_eq!(Bearer::token_of("Bearer"), None);
    let api = Api::start().await;
    let token = api.token(&["zones:read"]).await;
    let (status, _) = Api::call(
        api.http
            .get(api.url("/user/tokens/verify"))
            .header(AUTHORIZATION, format!("bearer   {token}  ")),
    )
    .await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn revoked_token_is_401() {
    let api = Api::start().await;
    let token = api.token(&["zones:read"]).await;
    let (id, _) = TokenFormat::parse(&token).unwrap();
    api.client.delete(&format!("wf/tokens/{id}")).await.unwrap();
    let list = api.client.list("wf/", None).await.unwrap();
    api.tokens.apply(&list, "wf/");
    let (status, body) = Api::call(api.get("/user/tokens/verify", Some(&token))).await;
    assert_eq!(status, 401);
    assert_eq!(Api::code(&body), 1007);
}

#[tokio::test]
async fn repeated_bad_tokens_are_rate_limited_then_released() {
    let api = Api::start_with(FailLimiter::with(3, Duration::from_millis(400))).await;
    let good = api.token(&["zones:read"]).await;
    for _ in 0..3 {
        let (status, _) = Api::call(api.get("/user/tokens/verify", Some("wf_bad"))).await;
        assert_eq!(status, 401);
    }
    let (status, body) = Api::call(api.get("/user/tokens/verify", Some(&good))).await;
    assert_eq!(status, 429);
    assert_eq!(Api::code(&body), 1007);
    tokio::time::sleep(Duration::from_millis(450)).await;
    let (status, _) = Api::call(api.get("/user/tokens/verify", Some(&good))).await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn unknown_route_needs_a_token_then_is_404() {
    let api = Api::start().await;
    let (status, body) = Api::call(api.get("/nothing/here", None)).await;
    assert_eq!(status, 401);
    assert_eq!(Api::code(&body), 1007);
    let token = api.token(&["zones:read"]).await;
    let (status, body) = Api::call(api.get("/nothing/here", Some(&token))).await;
    assert_eq!(status, 404);
    assert_eq!(Api::code(&body), 1002);
}

#[tokio::test]
async fn wrong_method_is_405_in_the_envelope() {
    let api = Api::start().await;
    let token = api.token(&["zones:read"]).await;
    let (status, body) = Api::call(
        api.http
            .post(api.url("/user/tokens/verify"))
            .header(AUTHORIZATION, format!("Bearer {token}")),
    )
    .await;
    assert_eq!(status, 405);
    assert_eq!(Api::code(&body), 1002);
}

#[test]
fn limiter_holds_at_most_max_ips() {
    let l = FailLimiter::new();
    for i in 0..(FailLimiter::MAX_IPS as u32 + 100) {
        l.fail(std::net::IpAddr::V4(std::net::Ipv4Addr::from(i)));
    }
    assert_eq!(l.tracked(), FailLimiter::MAX_IPS);
}
