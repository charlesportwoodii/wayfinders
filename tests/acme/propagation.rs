use crate::support;

use std::time::{Duration, Instant};

use support::fake_cloudflare::FakeCloudflare;
use wayfinder::acme::Propagation;

fn check(fake: &FakeCloudflare, timeout: Duration) -> Propagation {
    wayfinder::tls::RingProvider::install();
    Propagation::new(
        reqwest::Client::new(),
        fake.doh_url(),
        timeout,
        Duration::from_millis(50),
    )
}

#[tokio::test]
async fn wait_returns_when_value_visible() {
    let fake = FakeCloudflare::start(&["example.test"]).await;
    fake.set_visible_after(Some(Duration::from_millis(300)));
    fake.insert_record("zone-0", "_acme-challenge.dns.example.test", "other");
    fake.insert_record("zone-0", "_acme-challenge.dns.example.test", "want");
    let start = Instant::now();
    check(&fake, Duration::from_secs(2))
        .wait_for_txt("_acme-challenge.dns.example.test", "want")
        .await
        .unwrap();
    assert!(start.elapsed() >= Duration::from_millis(250));
}

#[tokio::test]
async fn wait_times_out() {
    let fake = FakeCloudflare::start(&["example.test"]).await;
    fake.set_visible_after(None);
    fake.insert_record("zone-0", "_acme-challenge.dns.example.test", "want");
    let e = check(&fake, Duration::from_millis(300))
        .wait_for_txt("_acme-challenge.dns.example.test", "want")
        .await
        .unwrap_err();
    assert!(
        e.to_string().contains("_acme-challenge.dns.example.test"),
        "{e}"
    );
}
