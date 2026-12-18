use crate::support;

use serde_json::Value;
use support::api_harness::ApiHarness as Api;

#[tokio::test]
async fn openapi_lists_every_route_and_bearer_scheme() {
    let api = Api::start().await;
    let resp = api
        .http
        .get(format!("https://localhost:{}/api/openapi.json", api.port))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let doc: Value = resp.json().await.unwrap();
    let paths = doc["paths"].as_object().unwrap();
    let want: [(&str, &[&str]); 8] = [
        ("/api/v1/zones", &["get", "post"]),
        ("/api/v1/zones/{zone_id}", &["get", "patch"]),
        ("/api/v1/zones/{zone_id}/dns_records", &["get", "post"]),
        ("/api/v1/zones/{zone_id}/dns_records/batch", &["post"]),
        (
            "/api/v1/zones/{zone_id}/dns_records/{id}",
            &["get", "patch", "put", "delete"],
        ),
        ("/api/v1/overrides/dns_records", &["get", "post"]),
        ("/api/v1/overrides/dns_records/batch", &["post"]),
        (
            "/api/v1/overrides/dns_records/{id}",
            &["get", "patch", "put", "delete"],
        ),
    ];
    for (path, methods) in want {
        let p = paths.get(path).unwrap_or_else(|| panic!("{path} missing"));
        for m in methods {
            assert!(p.get(*m).is_some(), "{m} {path} missing");
        }
    }
    assert_eq!(
        doc["components"]["securitySchemes"]["bearer"]["scheme"],
        "bearer"
    );
    assert!(doc["components"]["schemas"]["DnsRecord"].is_object());
}
