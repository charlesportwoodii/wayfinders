use crate::support;

use support::ui_harness::{UiHarness as Fixture, hidden};
use wayfinder::overrides::Overrides;
use wayfinder::store::SaveOutcome;

fn overrides_of(text: &str) -> Overrides {
    Overrides::parse(text).unwrap()
}

fn two_overrides() -> Overrides {
    overrides_of(
        "192.0.2.1 a.example.net
192.0.2.2 b.example.net # second
",
    )
}

async fn start() -> Fixture {
    Fixture::start_plain().await
}

#[tokio::test]
async fn override_added_and_saved() {
    let f = start().await;
    let page = f.page("/overrides").await;
    assert_eq!(hidden(&page, "index"), "0");

    let resp = f
        .post(
            "/overrides",
            &[
                ("action", "add"),
                ("index", "0"),
                ("host", "play.example.net"),
                ("ip", "192.0.2.7"),
                ("note", "Bedrock proxy"),
            ],
        )
        .await;
    assert_eq!(resp.status(), 303);
    assert_eq!(resp.headers().get("location").unwrap(), "/overrides");
    let (text, index) = f.kv("overrides").await.expect("saved");
    assert!(text.contains("192.0.2.7 play.example.net"), "{text}");
    assert!(text.contains("# Bedrock proxy"), "{text}");
    let page = f.page("/overrides").await;
    assert!(
        page.contains("play.example.net") && page.contains("192.0.2.7"),
        "{page}"
    );
    assert!(page.contains("Bedrock proxy"));
    assert_eq!(hidden(&page, "index"), index.to_string());

    // A bad address is refused and nothing is written.
    let resp = f
        .post(
            "/overrides",
            &[
                ("action", "add"),
                ("index", &index.to_string()),
                ("host", "x.example.net"),
                ("ip", "not-an-ip"),
                ("note", ""),
            ],
        )
        .await;
    assert_eq!(resp.status(), 422);
    assert!(resp.text().await.unwrap().contains("not-an-ip"));
    // A stale index is a conflict and nothing is overwritten.
    let resp = f
        .post(
            "/overrides",
            &[
                ("action", "add"),
                ("index", "1"),
                ("host", "y.example.net"),
                ("ip", "192.0.2.9"),
                ("note", ""),
            ],
        )
        .await;
    assert_eq!(resp.status(), 409);
    assert!(
        resp.text()
            .await
            .unwrap()
            .contains("Nothing was overwritten")
    );
    assert_eq!(f.kv("overrides").await.unwrap().0, text);
}

#[tokio::test]
async fn override_edit_and_delete() {
    let f = start().await;
    let out = f
        .writer
        .save_overrides(&two_overrides(), 0, false)
        .await
        .unwrap();
    let SaveOutcome::Saved { index } = out else {
        panic!("{out:?}")
    };
    let ix = index.to_string();
    let resp = f
        .post(
            "/overrides",
            &[
                ("action", "edit"),
                ("index", &ix),
                ("row", "1"),
                ("host", "b.example.net"),
                ("ip", "0.0.0.0"),
                ("note", ""),
            ],
        )
        .await;
    assert_eq!(resp.status(), 303);
    let (text, index) = f.kv("overrides").await.unwrap();
    assert!(text.contains("0.0.0.0 b.example.net"), "{text}");
    assert!(f.page("/overrides").await.contains("Blocked (0.0.0.0)"));

    let resp = f
        .post(
            "/overrides",
            &[
                ("action", "delete"),
                ("index", &index.to_string()),
                ("row", "0"),
            ],
        )
        .await;
    assert_eq!(resp.status(), 303);
    let (text, _) = f.kv("overrides").await.unwrap();
    assert!(
        !text.contains("a.example.net") && text.contains("b.example.net"),
        "{text}"
    );
}

#[tokio::test]
async fn clearing_overrides_asks_confirm() {
    let f = start().await;
    let out = f
        .writer
        .save_overrides(&two_overrides(), 0, false)
        .await
        .unwrap();
    let SaveOutcome::Saved { index } = out else {
        panic!("{out:?}")
    };
    let ix = index.to_string();

    let resp = f
        .post("/overrides", &[("action", "clear"), ("index", &ix)])
        .await;
    assert_eq!(resp.status(), 200);
    let page = resp.text().await.unwrap();
    assert!(page.contains("Clear all 2 overrides?"), "{page}");
    assert!(page.contains("name=\"confirm\" value=\"yes\""));
    let (text, now) = f.kv("overrides").await.unwrap();
    assert_eq!(now, index, "nothing written before the confirm");
    assert!(text.contains("a.example.net"));

    let resp = f
        .post(
            "/overrides",
            &[("action", "clear"), ("index", &ix), ("confirm", "yes")],
        )
        .await;
    assert_eq!(resp.status(), 303);
    let (text, _) = f.kv("overrides").await.unwrap();
    assert_eq!(text.trim(), "");
    assert!(!f.page("/overrides").await.contains("a.example.net"));
}
