use crate::support;

use support::ui_harness::{UiHarness as Fixture, hidden};
use wayfinder::config::{Protocol, SharedConfig};

async fn start() -> Fixture {
    Fixture::start_plain().await
}

#[tokio::test]
async fn forward_zone_added_writes_valid_hcl() {
    let f = start().await;
    let (_, index) = f.kv("shared.hcl").await.unwrap();
    let page = f.page("/forwards").await;
    assert_eq!(hidden(&page, "index"), index.to_string());
    assert!(page.contains("198.51.100.1:53"));

    let resp = f
        .post(
            "/forwards",
            &[
                ("action", "add_zone"),
                ("index", &index.to_string()),
                ("name", "lexa.example.test"),
                ("address", "192.0.2.53:853"),
                ("protocol", "tls"),
                ("tls_name", "dns.example.test"),
            ],
        )
        .await;
    assert_eq!(resp.status(), 303);
    let (hcl, index) = f.kv("shared.hcl").await.unwrap();
    let parsed = SharedConfig::parse(&hcl).expect("valid HCL");
    assert_eq!(parsed.forwards.len(), 1, "{hcl}");
    assert_eq!(
        parsed.forwards[0].name.to_ascii().trim_end_matches('.'),
        "lexa.example.test"
    );
    assert_eq!(parsed.forwards[0].upstreams[0].protocol, Protocol::Tls);
    assert_eq!(
        parsed.forwards[0].upstreams[0].tls_name.as_deref(),
        Some("dns.example.test")
    );
    assert_eq!(parsed.default_upstreams.len(), 1);
    assert!(f.page("/forwards").await.contains("lexa.example.test"));

    // Cache settings.
    let resp = f
        .post(
            "/forwards",
            &[
                ("action", "cache"),
                ("index", &index.to_string()),
                ("max_ttl", "60"),
                ("size", "1024"),
            ],
        )
        .await;
    assert_eq!(resp.status(), 303);
    let (hcl, index) = f.kv("shared.hcl").await.unwrap();
    let parsed = SharedConfig::parse(&hcl).unwrap();
    assert_eq!((parsed.cache.max_ttl, parsed.cache.size), (60, 1024));

    // The last default upstream cannot go: the check refuses it and the page says why.
    let resp = f
        .post(
            "/forwards",
            &[
                ("action", "remove_upstream"),
                ("index", &index.to_string()),
                ("group", "default"),
                ("row", "0"),
            ],
        )
        .await;
    assert_eq!(resp.status(), 422);
    assert!(
        resp.text()
            .await
            .unwrap()
            .contains("default upstreams are empty")
    );
    assert_eq!(f.kv("shared.hcl").await.unwrap().0, hcl);

    // An address that is not host:port is refused.
    let resp = f
        .post(
            "/forwards",
            &[
                ("action", "add_zone"),
                ("index", &index.to_string()),
                ("name", "other"),
                ("address", "nonsense"),
                ("protocol", "udp"),
                ("tls_name", ""),
            ],
        )
        .await;
    assert_eq!(resp.status(), 422);
}
