use crate::support;

use support::fake_cloudflare::FakeCloudflare;
use wayfinder::acme::CloudflareDns;

fn dns(fake: &FakeCloudflare) -> CloudflareDns {
    wayfinder::tls::RingProvider::install();
    CloudflareDns::new(reqwest::Client::new(), fake.api_base(), "token-1".into())
}

#[tokio::test]
async fn create_picks_longest_zone() {
    let fake = FakeCloudflare::start(&["example.test", "sub.example.test"]).await;
    let rec = dns(&fake)
        .create_txt("_acme-challenge.dns.sub.example.test", "v1")
        .await
        .unwrap();
    assert_eq!(rec.zone_id, "zone-1");
    assert_eq!(rec.name, "_acme-challenge.dns.sub.example.test");
    assert_eq!(
        fake.records(),
        vec![(
            "zone-1".to_string(),
            "_acme-challenge.dns.sub.example.test".to_string(),
            "v1".to_string()
        )]
    );
}

#[tokio::test]
async fn create_sends_bearer_token() {
    let fake = FakeCloudflare::start(&["example.test"]).await;
    dns(&fake)
        .create_txt("_acme-challenge.dns.example.test", "v1")
        .await
        .unwrap();
    let tokens = fake.tokens();
    assert!(!tokens.is_empty());
    assert!(tokens.iter().all(|t| t.as_deref() == Some("token-1")));
}

#[tokio::test]
async fn delete_removes_record() {
    let fake = FakeCloudflare::start(&["example.test"]).await;
    let d = dns(&fake);
    let rec = d
        .create_txt("_acme-challenge.dns.example.test", "v1")
        .await
        .unwrap();
    fake.insert_record("zone-0", "_acme-challenge.other.example.test", "keep");
    d.delete_txt(&rec).await.unwrap();
    assert_eq!(fake.records().len(), 1);
    assert_eq!(fake.records()[0].2, "keep");
}

#[tokio::test]
async fn unknown_zone_is_error() {
    let fake = FakeCloudflare::start(&["example.test"]).await;
    let e = dns(&fake)
        .create_txt("_acme-challenge.dns.example.net", "v1")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("dns.example.net"), "{e}");
    assert!(fake.records().is_empty());
}

#[tokio::test]
async fn api_error_text_reaches_error() {
    let fake = FakeCloudflare::start(&["example.test"]).await;
    fake.fail_api(403, "Authentication error");
    let e = dns(&fake)
        .create_txt("_acme-challenge.dns.example.test", "v1")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("Authentication error"), "{e}");
}
