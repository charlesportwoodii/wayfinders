use crate::support;

use reqwest::Method;
use serde_json::{Value, json};
use support::api_harness::ApiHarness as Api;

fn zone_text(hosts: usize) -> String {
    let mut t = String::from(
        "$ORIGIN example.test.\n$TTL 300\n@ IN SOA ns1.example.test. hostmaster.example.test. ( 2026010100 3600 600 86400 300 )\n@ IN NS ns1.example.test.\nns1 IN A 192.0.2.1\n",
    );
    for i in 0..hosts {
        t.push_str(&format!("h{i} IN A 192.0.2.{}\n", i + 10));
    }
    t
}

async fn started(hosts: usize) -> Api {
    let api = Api::start().await;
    api.seed_zone(&zone_text(hosts)).await;
    api
}

fn records(body: &Value) -> Vec<Value> {
    body["result"].as_array().unwrap().clone()
}

async fn record_id(api: &Api, token: &str, name: &str) -> String {
    let (_, body) = Api::call(api.get(
        &format!("/zones/example.test/dns_records?name={name}"),
        Some(token),
    ))
    .await;
    records(&body)[0]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn list_shows_only_readable_zones() {
    let api = started(0).await;
    let all = api.token(&["zones:read"]).await;
    let (status, body) = Api::call(api.get("/zones", Some(&all))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"][0]["id"], "example.test");
    assert!(body["result"][0]["modify_index"].as_u64().unwrap() > 0);
    assert_eq!(body["result_info"]["total_count"], 1);
    let other = api.token(&["zones:read:example.net"]).await;
    let (status, body) = Api::call(api.get("/zones", Some(&other))).await;
    assert_eq!(status, 200);
    assert_eq!(body["result"].as_array().unwrap().len(), 0);
    let (status, body) = Api::call(api.get("/zones?per_page=1001", Some(&all))).await;
    assert_eq!(status, 422);
    assert_eq!(Api::code(&body), 1001);
}

#[tokio::test]
async fn overrides_only_token_gets_403_on_zone_list() {
    let api = started(0).await;
    let t = api.token(&["overrides:write"]).await;
    let (status, body) = Api::call(api.get("/zones", Some(&t))).await;
    assert_eq!(status, 403);
    assert_eq!(Api::code(&body), 1008);
}

#[tokio::test]
async fn zone_id_with_trailing_dot_and_case_finds_zone() {
    let api = started(1).await;
    let t = api.token(&["zones:read:example.test"]).await;
    let (status, body) = Api::call(api.get("/zones/Example.Test.", Some(&t))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["name"], "example.test");
    assert_eq!(body["result"]["soa"]["mname"], "ns1.example.test");
    let (status, _) = Api::call(api.get("/zones/example.net", Some(&t))).await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn post_record_bumps_serial_and_writes_history() {
    let api = started(0).await;
    let t = api.token(&["zones:write:example.test"]).await;
    let (_, before) = Api::call(api.get("/zones/example.test", Some(&t))).await;
    let (status, body) = Api::call(api.send(
        Method::POST,
        "/zones/example.test/dns_records",
        Some(&t),
        json!({"name": "web", "type": "A", "content": "192.0.2.80", "ttl": 600, "comment": "front"}),
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["name"], "web.example.test");
    assert_eq!(body["result"]["comment"], "front");
    let (_, after) = Api::call(api.get("/zones/example.test", Some(&t))).await;
    assert!(after["result"]["soa"]["serial"].as_u64() > before["result"]["soa"]["serial"].as_u64());
    assert!(
        !api.writer
            .history("zones/example.test")
            .await
            .unwrap()
            .is_empty()
    );
    let (text, _) = api
        .writer
        .read("zones/example.test")
        .await
        .unwrap()
        .unwrap();
    assert!(String::from_utf8(text).unwrap().contains("192.0.2.80"));
}

#[tokio::test]
async fn patch_record_returns_new_id_and_ttl_patch_keeps_it() {
    let api = started(2).await;
    let t = api.token(&["zones:write"]).await;
    let id = record_id(&api, &t, "h0.example.test").await;
    let (status, body) = Api::call(api.send(
        Method::PATCH,
        &format!("/zones/example.test/dns_records/{id}"),
        Some(&t),
        json!({"ttl": 60}),
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["id"], id.as_str());
    assert_eq!(body["result"]["ttl"], 60);
    let (status, body) = Api::call(api.send(
        Method::PATCH,
        &format!("/zones/example.test/dns_records/{id}"),
        Some(&t),
        json!({"content": "192.0.2.99"}),
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    let new_id = body["result"]["id"].as_str().unwrap();
    assert_ne!(new_id, id);
    let (status, body) =
        Api::call(api.get(&format!("/zones/example.test/dns_records/{id}"), Some(&t))).await;
    assert_eq!(status, 404, "{body}");
}

#[tokio::test]
async fn delete_more_than_half_needs_confirm_bulk() {
    let api = started(0).await;
    let t = api.token(&["zones:write"]).await;
    let (_, body) = Api::call(api.get("/zones/example.test/dns_records", Some(&t))).await;
    let editable: Vec<Value> = records(&body)
        .into_iter()
        .filter(|r| r["read_only"].is_null())
        .collect();
    let deletes: Vec<Value> = editable.iter().map(|r| json!({"id": r["id"]})).collect();
    let (status, body) = Api::call(api.send(
        Method::POST,
        "/zones/example.test/dns_records/batch",
        Some(&t),
        json!({"deletes": deletes}),
    ))
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(Api::code(&body), 1004);
    let (status, body) = Api::call(api.send(
        Method::POST,
        "/zones/example.test/dns_records/batch",
        Some(&t),
        json!({"deletes": deletes, "confirm_bulk": true}),
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["result"]["deletes"].as_array().unwrap().len(),
        editable.len()
    );
}

#[tokio::test]
async fn patch_soa_changes_only_given_fields() {
    let api = started(0).await;
    let t = api.token(&["zones:write:example.test"]).await;
    let (status, body) = Api::call(api.send(
        Method::PATCH,
        "/zones/example.test",
        Some(&t),
        json!({"soa": {"refresh": 7200}}),
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["soa"]["refresh"], 7200);
    assert_eq!(body["result"]["soa"]["retry"], 600);
    assert_eq!(body["result"]["soa"]["mname"], "ns1.example.test");
}

#[tokio::test]
async fn stale_if_match_is_412_and_nothing_is_saved() {
    let api = started(0).await;
    let t = api.token(&["zones:write"]).await;
    let (_, body) = Api::call(api.get("/zones/example.test", Some(&t))).await;
    let index = body["result"]["modify_index"].as_u64().unwrap();
    let (status, body) = Api::call(
        api.send(
            Method::POST,
            "/zones/example.test/dns_records",
            Some(&t),
            json!({"name": "x", "type": "A", "content": "192.0.2.5"}),
        )
        .header("If-Match", format!("\"{}\"", index + 1000)),
    )
    .await;
    assert_eq!(status, 412, "{body}");
    assert_eq!(Api::code(&body), 1005);
    let (status, _) = Api::call(
        api.send(
            Method::POST,
            "/zones/example.test/dns_records",
            Some(&t),
            json!({"name": "x", "type": "A", "content": "192.0.2.5"}),
        )
        .header("If-Match", format!("\"{index}\"")),
    )
    .await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn read_while_consul_down_has_null_index_and_message() {
    let mut api = started(1).await;
    let t = api.token(&["zones:read"]).await;
    api.consul.stop();
    let (status, body) = Api::call(api.get("/zones/example.test", Some(&t))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["modify_index"], Value::Null);
    assert_eq!(body["messages"][0]["code"], 1006);
    let (status, body) = Api::call(api.get("/zones/example.test/dns_records", Some(&t))).await;
    assert_eq!(status, 200, "{body}");
    assert!(records(&body).len() > 1);
}

#[tokio::test]
async fn create_zone_needs_all_zones_write() {
    let api = Api::start().await;
    let body = json!({"name": "example.net", "soa": {"mname": "ns1.example.net", "rname": "hostmaster.example.net"}});
    let one = api.token(&["zones:write:example.net"]).await;
    let (status, _) = Api::call(api.send(Method::POST, "/zones", Some(&one), body.clone())).await;
    assert_eq!(status, 403);
    let all = api.token(&["zones:write"]).await;
    let (status, created) =
        Api::call(api.send(Method::POST, "/zones", Some(&all), body.clone())).await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(created["result"]["record_count"], 1);
    let (status, again) = Api::call(api.send(Method::POST, "/zones", Some(&all), body)).await;
    assert_eq!(status, 409, "{again}");
}

#[tokio::test]
async fn read_scope_cannot_write() {
    let api = started(0).await;
    let t = api.token(&["zones:read"]).await;
    let (status, body) = Api::call(api.send(
        Method::POST,
        "/zones/example.test/dns_records",
        Some(&t),
        json!({"name": "x", "type": "A", "content": "192.0.2.5"}),
    ))
    .await;
    assert_eq!(status, 403, "{body}");
}

#[tokio::test]
async fn get_put_and_delete_one_record() {
    let api = started(2).await;
    let t = api.token(&["zones:write"]).await;
    let id = record_id(&api, &t, "h1.example.test").await;
    let path = format!("/zones/example.test/dns_records/{id}");
    let (status, body) = Api::call(api.get(&path, Some(&t))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["content"], "192.0.2.11");
    let (status, body) = Api::call(api.send(
        Method::PUT,
        &path,
        Some(&t),
        json!({"name": "h1", "type": "AAAA", "content": "2001:db8::11", "ttl": 120}),
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["type"], "AAAA");
    let new_id = body["result"]["id"].as_str().unwrap().to_string();
    let (status, body) = Api::call(api.send(
        Method::DELETE,
        &format!("/zones/example.test/dns_records/{new_id}"),
        Some(&t),
        Value::Null,
    ))
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["id"], new_id.as_str());
    let (text, _) = api
        .writer
        .read("zones/example.test")
        .await
        .unwrap()
        .unwrap();
    let text = String::from_utf8(text).unwrap();
    assert!(
        !text.contains("192.0.2.11") && !text.contains("2001:db8::11"),
        "{text}"
    );
}

#[tokio::test]
async fn write_while_consul_down_is_503() {
    let mut api = started(1).await;
    let t = api.token(&["zones:write"]).await;
    api.consul.stop();
    let (status, body) = Api::call(api.send(
        Method::POST,
        "/zones/example.test/dns_records",
        Some(&t),
        json!({"name": "x", "type": "A", "content": "192.0.2.5"}),
    ))
    .await;
    assert_eq!(status, 503, "{body}");
    assert_eq!(Api::code(&body), 1006);
}
