use crate::support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use hickory_proto::op::{Query, ResponseCode};
use hickory_proto::rr::{Name, RData, RecordType};
use reqwest::Method;
use serde_json::{Value, json};
use support::api_harness::ApiHarness as Api;
use support::no_upstream::NoUpstream;
use wayfinder::dns::Engine;
use wayfinder::overrides::Overrides;

const LIST: &str = "192.0.2.5 nas.example.test files.example.test media.example.test # rack\n";

async fn seeded() -> Api {
    let api = Api::start().await;
    let list = Overrides::parse(LIST).unwrap();
    let out = api.writer.save_overrides(&list, 0, false).await.unwrap();
    assert!(
        matches!(out, wayfinder::store::SaveOutcome::Saved { .. }),
        "{out:?}"
    );
    api
}

async fn stored(api: &Api) -> String {
    let (v, _) = api.writer.read("overrides").await.unwrap().unwrap();
    String::from_utf8(v).unwrap()
}

async fn id_of(api: &Api, t: &str, name: &str) -> String {
    let (_, body) =
        Api::call(api.get(&format!("/overrides/dns_records?name={name}"), Some(t))).await;
    body["result"][0]["id"].as_str().unwrap().to_string()
}

fn post(api: &Api, t: &str, body: Value) -> reqwest::RequestBuilder {
    api.send(Method::POST, "/overrides/dns_records", Some(t), body)
}

#[tokio::test]
async fn post_override_then_resolves_over_dns() {
    let api = Api::start().await;
    let t = api.token(&["overrides:write"]).await;
    let (status, body) = Api::call(post(
        &api,
        &t,
        json!({"name": "agent.example.test", "content": "192.0.2.50"}),
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["type"], "A");
    assert_eq!(body["result"]["ttl"], 3600);
    let engine = Engine::new(api.snapshot.clone(), Arc::new(NoUpstream));
    let q = Query::query(
        Name::from_ascii("agent.example.test.").unwrap(),
        RecordType::A,
    );
    let t0 = Instant::now();
    loop {
        let res = engine.resolve(&q).await;
        if res.rcode == ResponseCode::NoError && !res.answers.is_empty() {
            assert!(matches!(&res.answers[0].data, RData::A(a) if a.0.to_string() == "192.0.2.50"));
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "override never answered"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn same_name_and_ip_twice_is_409() {
    let api = seeded().await;
    let t = api.token(&["overrides:write"]).await;
    let (status, body) = Api::call(post(
        &api,
        &t,
        json!({"name": "nas.example.test", "content": "192.0.2.5"}),
    ))
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(Api::code(&body), 1003);
}

#[tokio::test]
async fn aaaa_beside_a_is_allowed() {
    let api = seeded().await;
    let t = api.token(&["overrides:write"]).await;
    let (status, body) = Api::call(post(
        &api,
        &t,
        json!({"name": "nas.example.test", "content": "2001:db8::5"}),
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["type"], "AAAA");
    let (_, list) =
        Api::call(api.get("/overrides/dns_records?name=nas.example.test", Some(&t))).await;
    assert_eq!(list["result"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn patch_ip_on_shared_line_splits() {
    let api = seeded().await;
    let t = api.token(&["overrides:write"]).await;
    let id = id_of(&api, &t, "files.example.test").await;
    let (status, body) = Api::call(api.send(
        Method::PATCH,
        &format!("/overrides/dns_records/{id}"),
        Some(&t),
        json!({"content": "192.0.2.6"}),
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    assert_ne!(body["result"]["id"], id.as_str());
    let text = stored(&api).await;
    assert!(
        text.contains("192.0.2.5 nas.example.test media.example.test # rack"),
        "{text}"
    );
    assert!(
        text.contains("192.0.2.6 files.example.test # rack"),
        "{text}"
    );
}

#[tokio::test]
async fn delete_last_override_needs_confirm_empty() {
    let api = Api::start().await;
    let t = api.token(&["overrides:write"]).await;
    let (_, body) = Api::call(post(
        &api,
        &t,
        json!({"name": "only.example.test", "content": "192.0.2.7"}),
    ))
    .await;
    let id = body["result"]["id"].as_str().unwrap().to_string();
    let path = format!("/overrides/dns_records/{id}");
    let (status, body) = Api::call(api.send(Method::DELETE, &path, Some(&t), Value::Null)).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(Api::code(&body), 1004);
    let (status, body) = Api::call(api.send(
        Method::DELETE,
        &format!("{path}?confirm_empty=true"),
        Some(&t),
        Value::Null,
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["id"], id.as_str());
}

#[tokio::test]
async fn read_scope_cannot_write() {
    let api = seeded().await;
    let r = api.token(&["overrides:read"]).await;
    let (status, body) = Api::call(api.get("/overrides/dns_records", Some(&r))).await;
    assert_eq!(status, 200);
    assert_eq!(body["result"].as_array().unwrap().len(), 3);
    assert!(body["result_info"]["modify_index"].as_u64().unwrap() > 0);
    let (status, _) = Api::call(post(
        &api,
        &r,
        json!({"name": "x.example.test", "content": "192.0.2.9"}),
    ))
    .await;
    assert_eq!(status, 403);
    let z = api.token(&["zones:write"]).await;
    let (status, _) = Api::call(api.get("/overrides/dns_records", Some(&z))).await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn batch_changes_overrides_in_one_save() {
    let api = seeded().await;
    let t = api.token(&["overrides:write"]).await;
    let media = id_of(&api, &t, "media.example.test").await;
    let (status, body) = Api::call(api.send(
        Method::POST,
        "/overrides/dns_records/batch",
        Some(&t),
        json!({"deletes": [{"id": media}], "posts": [{"name": "tv.example.test", "content": "192.0.2.8", "comment": "den"}]}),
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    let text = stored(&api).await;
    assert!(!text.contains("media"), "{text}");
    assert!(text.contains("192.0.2.8 tv.example.test # den"), "{text}");
}

#[tokio::test]
async fn read_while_consul_down_comes_from_local_copy() {
    let mut api = seeded().await;
    let t = api.token(&["overrides:read"]).await;
    let t0 = Instant::now();
    while api.snapshot.load().overrides.is_empty() {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "overrides never synced"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    api.consul.stop();
    let (status, body) = Api::call(api.get("/overrides/dns_records", Some(&t))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"].as_array().unwrap().len(), 3);
    assert!(body["result_info"]["modify_index"].is_null());
    assert_eq!(body["messages"][0]["code"], 1006);
}

#[tokio::test]
async fn stale_if_match_is_412() {
    let api = seeded().await;
    let t = api.token(&["overrides:write"]).await;
    let (status, body) = Api::call(
        post(
            &api,
            &t,
            json!({"name": "x.example.test", "content": "192.0.2.9"}),
        )
        .header("If-Match", "\"1\""),
    )
    .await;
    assert_eq!(status, 412, "{body}");
    assert_eq!(Api::code(&body), 1005);
    assert!(!stored(&api).await.contains("x.example.test"));
}
