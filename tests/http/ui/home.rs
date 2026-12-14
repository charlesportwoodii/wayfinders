use crate::support;

use support::ui_harness::{PREFIX, UiHarness as Fixture};

async fn start() -> Fixture {
    Fixture::start_plain().await
}

#[tokio::test]
async fn problems_banner_shown_on_every_page() {
    let f = start().await;
    // A write that skips the writer: the syncer refuses to apply it and holds the old value.
    let ok = f
        .client
        .cas_put(&format!("{PREFIX}overrides"), b"not an ip address\n", 0, 0)
        .await
        .unwrap();
    assert!(ok);
    let mut seen = String::new();
    for _ in 0..100 {
        seen = f.page("/status").await;
        if seen.contains("wf/overrides") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(
        seen.contains("wf/overrides"),
        "the syncer never reported the problem: {seen}"
    );
    for path in [
        "/",
        "/zones",
        "/overrides",
        "/forwards",
        "/history",
        "/status",
        "/history/overrides",
    ] {
        let page = f.page(path).await;
        assert!(page.contains("role=\"alert\""), "{path}: no banner");
        assert!(
            page.contains("<strong>wf/overrides</strong>"),
            "{path}: {page}"
        );
        assert!(
            page.contains("not a valid IP address"),
            "{path}: detail missing"
        );
    }
}
