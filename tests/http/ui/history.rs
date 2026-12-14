use crate::support;

use hickory_proto::rr::Name;
use support::ui_harness::{UiHarness as Fixture, hidden};
use wayfinder::overrides::Overrides;
use wayfinder::store::SaveOutcome;
use wayfinder::zone::Zone;

fn fixture_zone() -> Zone {
    let text = std::fs::read_to_string("tests/fixtures/zones/example.test.db").unwrap();
    Zone::parse("example.test.", &text).unwrap()
}

fn origin() -> Name {
    Name::from_ascii("example.test.").unwrap()
}

fn overrides_of(text: &str) -> Overrides {
    Overrides::parse(text).unwrap()
}

async fn start() -> Fixture {
    Fixture::start_plain().await
}

#[tokio::test]
async fn history_lists_and_restores() {
    let f = start().await;
    let first = overrides_of("192.0.2.1 a.example.net\n");
    let SaveOutcome::Saved { index } = f.writer.save_overrides(&first, 0, false).await.unwrap()
    else {
        panic!("first save")
    };
    let second = overrides_of("192.0.2.1 a.example.net\n192.0.2.2 b.example.net\n");
    let out = f
        .writer
        .save_overrides(&second, index, false)
        .await
        .unwrap();
    assert!(matches!(out, SaveOutcome::Saved { .. }));

    let page = f.page("/history/overrides").await;
    assert!(
        page.contains("192.0.2.2 b.example.net"),
        "diff shows the line a restore removes: {page}"
    );
    assert!(page.contains("<div class=\"del\">"));
    assert!(
        !page.contains("<div class=\"add\">"),
        "the old version has nothing the live one lacks"
    );
    let entries = f.writer.history("overrides").await.unwrap();
    assert_eq!(entries.len(), 1);
    let ms = entries[0]
        .at
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
        .to_string();
    assert!(page.contains(&format!("at={ms}")), "{page}");

    let idx = hidden(&page, "index");
    let resp = f
        .post(
            "/history/overrides/restore",
            &[("at", &ms), ("index", &idx)],
        )
        .await;
    assert_eq!(resp.status(), 303);
    assert_eq!(
        resp.headers().get("location").unwrap(),
        "/history/overrides"
    );
    let (text, _) = f.kv("overrides").await.unwrap();
    assert_eq!(text, first.to_text());
    // The restore is itself a change with a history entry.
    assert_eq!(f.writer.history("overrides").await.unwrap().len(), 2);

    // Zone keys carry a slash: the encoded form reaches the same page.
    let zi = f.seed(fixture_zone()).await;
    let mut z = fixture_zone();
    z.records.pop();
    let today = f.writer.today();
    f.writer
        .save_zone(&origin(), z, zi, true, today)
        .await
        .unwrap();
    let page = f.page("/history/zones%2Fexample.test").await;
    assert!(page.contains("zones/example.test"), "{page}");
    let list = f.page("/history").await;
    assert!(
        list.contains("zones/example.test") && list.contains("overrides"),
        "{list}"
    );
    let resp = f.get("/history?item=overrides").await;
    assert_eq!(resp.status(), 303);
    assert_eq!(
        resp.headers().get("location").unwrap(),
        "/history/overrides"
    );
}

#[tokio::test]
async fn history_restore_conflicts_when_live_key_changed() {
    let f = start().await;
    let first = overrides_of(
        "192.0.2.1 a.example.net
",
    );
    let SaveOutcome::Saved { index } = f.writer.save_overrides(&first, 0, false).await.unwrap()
    else {
        panic!("first save")
    };
    let second = overrides_of(
        "192.0.2.1 a.example.net
192.0.2.2 b.example.net
",
    );
    let SaveOutcome::Saved { index } = f
        .writer
        .save_overrides(&second, index, false)
        .await
        .unwrap()
    else {
        panic!("second save")
    };
    let page = f.page("/history/overrides").await;
    assert_eq!(hidden(&page, "index"), index.to_string());
    let ms = hidden(&page, "at");
    // Another editor saves after the page was rendered.
    let third = overrides_of(
        "192.0.2.3 c.example.net
",
    );
    let out = f.writer.save_overrides(&third, index, false).await.unwrap();
    assert!(matches!(out, SaveOutcome::Saved { .. }));
    let (before, before_index) = f.kv("overrides").await.unwrap();

    let resp = f
        .post(
            "/history/overrides/restore",
            &[("at", &ms), ("index", &index.to_string())],
        )
        .await;
    assert_eq!(resp.status(), 409);
    let (after, after_index) = f.kv("overrides").await.unwrap();
    assert_eq!(after, before, "a conflicting restore writes nothing");
    assert_eq!(after_index, before_index);
}
