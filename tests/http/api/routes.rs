use crate::support;

use support::api_harness::ApiHarness as Api;

#[tokio::test]
async fn api_request_counted_by_route_template_and_status() {
    let api = Api::start().await;
    let t = api.token(&["zones:read"]).await;
    let (status, _) = Api::call(api.get("/zones/example.test", Some(&t))).await;
    assert_eq!(status, 404);
    let (status, _) = Api::call(api.get("/zones/example.net", Some(&t))).await;
    assert_eq!(status, 404);
    let (status, _) = Api::call(api.get("/user/tokens/verify", None)).await;
    assert_eq!(status, 401);
    let s = api.metrics.snapshot();
    assert_eq!(
        s.value(
            "api_requests_total",
            &[("route", "/api/v1/zones/{zone}"), ("status", "404")]
        ),
        Some(2.0)
    );
    assert_eq!(
        s.value(
            "api_requests_total",
            &[("route", "/api/v1/user/tokens/verify"), ("status", "401")]
        ),
        Some(1.0)
    );
}
