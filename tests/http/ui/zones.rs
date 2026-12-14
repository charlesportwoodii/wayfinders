use crate::support;

use hickory_proto::rr::Name;
use support::fake_consul::FakeConsul;
use support::ui_harness::{PREFIX, UiHarness as Fixture, hidden};
use wayfinder::zone::Zone;

const ZONE_KEY: &str = "zones/example.test";

fn fixture_zone() -> Zone {
    let text = std::fs::read_to_string("tests/fixtures/zones/example.test.db").unwrap();
    Zone::parse("example.test.", &text).unwrap()
}

fn small_zone(records: usize) -> Zone {
    let mut t = String::from(
        "$ORIGIN example.test.\n$TTL 300\n@ IN SOA ns.example.test. admin.example.test. ( 1 3600 600 86400 300 )\n",
    );
    for i in 0..records {
        t.push_str(&format!("h{i} IN A 192.0.2.{}\n", i + 1));
    }
    Zone::parse("example.test.", &t).unwrap()
}

/// A logged-in UI over the given fake Consul.
async fn start_with(consul: FakeConsul) -> Fixture {
    Fixture::start_with(consul, Fixture::empty_shared()).await
}

async fn start() -> Fixture {
    start_with(FakeConsul::start().await).await
}

impl Fixture {
    async fn kv_text(&self) -> (String, u64) {
        let (v, i) = self
            .writer
            .read(ZONE_KEY)
            .await
            .unwrap()
            .expect("zone in KV");
        (String::from_utf8(v).unwrap(), i)
    }

    async fn kv_zone(&self) -> Zone {
        Zone::parse("example.test.", &self.kv_text().await.0).unwrap()
    }
}

fn idx_of(z: &Zone, name: &str) -> usize {
    let n = Name::from_ascii(name).unwrap();
    z.records.iter().position(|r| r.name == n).expect("record")
}

#[tokio::test]
async fn cname_target_with_a_dot_is_absolute() {
    let f = start().await;
    let index = f.seed(fixture_zone()).await;
    let page = f.page("/zones/example.test").await;
    assert!(page.contains("Targets with a dot are full names"), "{page}");
    let resp = f
        .post(
            "/zones/example.test/records",
            &[
                ("index", &index.to_string()),
                ("type", "CNAME"),
                ("name", "gl"),
                ("value", "eth0.if.gitlab.lexa"),
                ("ttl", ""),
                ("note", ""),
            ],
        )
        .await;
    assert_eq!(resp.status(), 303);
    let (text, _) = f.kv_text().await;
    assert!(
        text.contains(
            "gl.example.test. IN CNAME eth0.if.gitlab.lexa.
"
        ),
        "{text}"
    );
}

#[tokio::test]
async fn add_record_appears_and_serial_bumps() {
    let f = start().await;
    let index = f.seed(fixture_zone()).await;
    let before = f.kv_zone().await.soa.serial;

    let page = f.page("/zones/example.test").await;
    assert_eq!(hidden(&page, "index"), index.to_string());
    let resp = f
        .post(
            "/zones/example.test/records",
            &[
                ("index", &index.to_string()),
                ("type", "A"),
                ("name", "grafana"),
                ("value", "192.0.2.50"),
                ("ttl", ""),
                ("note", ""),
            ],
        )
        .await;
    assert_eq!(resp.status(), 303);
    assert_eq!(
        resp.headers().get("location").unwrap(),
        "/zones/example.test"
    );

    let (text, new_index) = f.kv_text().await;
    assert!(
        text.contains("grafana.example.test. IN A 192.0.2.50"),
        "{text}"
    );
    assert_ne!(new_index, index);
    assert!(f.kv_zone().await.soa.serial > before);
    let page = f.page("/zones/example.test").await;
    assert!(page.contains("grafana"), "{page}");
    assert!(page.contains("192.0.2.50"));
}

#[tokio::test]
async fn edit_with_stale_index_shows_conflict() {
    let f = start().await;
    let index = f.seed(fixture_zone()).await;
    let i = idx_of(&f.kv_zone().await, "www.example.test.");
    // Two forms rendered from the same version.
    let a = f.page(&format!("/zones/example.test?edit={i}")).await;
    let b = f.page(&format!("/zones/example.test?edit={i}")).await;
    assert_eq!(hidden(&a, "index"), index.to_string());
    assert_eq!(hidden(&b, "index"), index.to_string());

    let path = format!("/zones/example.test/records/{i}");
    let edit = |ip: &'static str, note: &'static str| {
        [
            ("index", index.to_string()),
            ("type", "A".into()),
            ("name", "www".into()),
            ("value", ip.into()),
            ("ttl", "".into()),
            ("note", note.into()),
        ]
    };
    let one = edit("192.0.2.77", "first edit");
    let fields: Vec<(&str, &str)> = one.iter().map(|(k, v)| (*k, v.as_str())).collect();
    assert_eq!(f.post(&path, &fields).await.status(), 303);

    let two = edit("192.0.2.88", "second edit");
    let fields: Vec<(&str, &str)> = two.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let resp = f.post(&path, &fields).await;
    assert_eq!(resp.status(), 409);
    let page = resp.text().await.unwrap();
    assert!(
        page.contains("This zone changed on another node while you were editing"),
        "{page}"
    );
    assert!(page.contains("Nothing was overwritten"));
    assert!(page.contains("Reload"));

    let (text, _) = f.kv_text().await;
    assert!(text.contains("192.0.2.77"), "{text}");
    assert!(text.contains("first edit"));
    assert!(!text.contains("192.0.2.88"));
    assert!(!text.contains("second edit"));
}

#[tokio::test]
async fn invalid_record_shows_issue_and_writes_nothing() {
    let f = start().await;
    let index = f.seed(fixture_zone()).await;
    let ix = index.to_string();
    let add = |t: &'static str, name: &'static str, value: &'static str| {
        let f = &f;
        let ix = ix.clone();
        async move {
            f.post(
                "/zones/example.test/records",
                &[
                    ("index", &ix),
                    ("type", t),
                    ("name", name),
                    ("value", value),
                    ("ttl", ""),
                    ("note", ""),
                ],
            )
            .await
        }
    };
    // A CNAME next to the A record at www: the zone check refuses it.
    let resp = add("CNAME", "www", "host").await;
    assert_eq!(resp.status(), 422);
    let page = resp.text().await.unwrap();
    assert!(page.contains("has a CNAME and other data"), "{page}");
    // A value that is not an address.
    let resp = add("A", "bad", "not-an-ip").await;
    assert_eq!(resp.status(), 422);
    assert!(resp.text().await.unwrap().contains("not an IPv4 address"));
    // A name outside the zone.
    let resp = add("A", "x.other.test.", "192.0.2.9").await;
    assert_eq!(resp.status(), 422);
    assert!(
        resp.text()
            .await
            .unwrap()
            .contains("not inside example.test.")
    );

    let (_, now) = f.kv_text().await;
    assert_eq!(now, index, "nothing was written");
}

#[tokio::test]
async fn raw_record_shown_read_only_and_kept() {
    let f = start().await;
    let index = f.seed(fixture_zone()).await;
    let page = f.page("/zones/example.test").await;
    assert!(page.contains("CAA"), "{page}");
    assert!(page.contains("ca.example.net"));
    assert!(page.contains("t-raw"));
    assert!(page.contains("read-only"));
    // The SOA panel is on the page.
    assert!(page.contains("hostmaster.example.test."));

    // No edit or delete URL exists for the raw row: only UI records have an index.
    let z = fixture_zone();
    let last_ui = z.records.len();
    assert!(
        !page.contains(&format!("/records/{last_ui}")),
        "raw row has no actions"
    );

    let resp = f
        .post(
            "/zones/example.test/records",
            &[
                ("index", &index.to_string()),
                ("type", "A"),
                ("name", "new"),
                ("value", "192.0.2.60"),
            ],
        )
        .await;
    assert_eq!(resp.status(), 303);
    let (text, _) = f.kv_text().await;
    assert!(text.contains("CAA 0 issue \"ca.example.net\""), "{text}");
}

#[tokio::test]
async fn note_saved_as_trailing_comment() {
    let f = start().await;
    let index = f.seed(fixture_zone()).await;
    let resp = f
        .post(
            "/zones/example.test/records",
            &[
                ("index", &index.to_string()),
                ("type", "A"),
                ("name", "grafana"),
                ("value", "192.0.2.50"),
                ("ttl", "1h"),
                ("note", "Dashboards"),
            ],
        )
        .await;
    assert_eq!(resp.status(), 303);
    let (text, _) = f.kv_text().await;
    assert!(
        text.contains("grafana.example.test. 3600 IN A 192.0.2.50 ; Dashboards"),
        "{text}"
    );
    let page = f.page("/zones/example.test").await;
    assert!(page.contains("Dashboards"));
}

#[tokio::test]
async fn bulk_delete_asks_confirm() {
    let f = start().await;
    let index = f.seed(small_zone(2)).await;
    let ix = index.to_string();
    // Deleting one of two records removes half: allowed. Deleting the only left one is not.
    let resp = f
        .post("/zones/example.test/records/0/delete", &[("index", &ix)])
        .await;
    assert_eq!(resp.status(), 303);
    let (_, ix2) = f.kv_text().await;
    let ix2 = ix2.to_string();

    let resp = f
        .post("/zones/example.test/records/0/delete", &[("index", &ix2)])
        .await;
    assert_eq!(resp.status(), 200);
    let page = resp.text().await.unwrap();
    assert!(page.contains("removes 1 of 1 records"), "{page}");
    assert!(page.contains("name=\"confirm_bulk\""));
    assert_eq!(f.kv_zone().await.records.len(), 1, "nothing deleted yet");

    let resp = f
        .post(
            "/zones/example.test/records/0/delete",
            &[("index", &ix2), ("confirm_bulk", "1")],
        )
        .await;
    assert_eq!(resp.status(), 303);
    assert_eq!(f.kv_zone().await.records.len(), 0);
}

#[tokio::test]
async fn delete_zone_requires_confirm_and_writes_tombstone() {
    let f = start().await;
    let index = f.seed(fixture_zone()).await;
    let ix = index.to_string();

    let resp = f
        .post("/zones/example.test/delete", &[("index", &ix)])
        .await;
    assert_eq!(resp.status(), 200);
    let page = resp.text().await.unwrap();
    assert!(page.contains("name=\"confirm\""), "{page}");
    assert!(
        f.writer.read(ZONE_KEY).await.unwrap().is_some(),
        "still there"
    );

    let resp = f
        .post(
            "/zones/example.test/delete",
            &[("index", &ix), ("confirm", "yes")],
        )
        .await;
    assert_eq!(resp.status(), 303);
    assert_eq!(resp.headers().get("location").unwrap(), "/zones");
    assert!(f.writer.read(ZONE_KEY).await.unwrap().is_none());
    let tomb = f.writer.read("deleted/example.test").await.unwrap();
    assert!(tomb.is_some(), "tombstone written");
}

#[tokio::test]
async fn filter_box_filters_rows() {
    let f = start().await;
    f.seed(fixture_zone()).await;
    let all = f.page("/zones/example.test").await;
    assert!(all.contains("host"));
    assert!(all.contains("web front"));

    let by_name = f.page("/zones/example.test?q=ns1").await;
    assert!(by_name.contains("ns1"));
    assert!(!by_name.contains("web front"));
    assert!(!by_name.contains("2001:db8::10"));

    let by_note = f.page("/zones/example.test?q=WEB+FRONT").await;
    assert!(by_note.contains("web front"));
    assert!(!by_note.contains("2001:db8::10"));

    let by_type = f.page("/zones/example.test?type=AAAA").await;
    assert!(by_type.contains("2001:db8::10"));
    assert!(!by_type.contains("web front"));
}

#[tokio::test]
async fn create_zone_rejects_bad_names_and_writes_nothing() {
    let f = start().await;
    for bad in ["a/b", "..", "a b.test", "bad..test", "über.test"] {
        let resp = f
            .post(
                "/zones",
                &[
                    ("name", bad),
                    ("mname", "ns1.example.org."),
                    ("rname", "hostmaster.example.org."),
                ],
            )
            .await;
        assert_eq!(resp.status(), 422, "{bad}");
        assert!(
            resp.text()
                .await
                .unwrap()
                .contains("is not a valid zone name"),
            "{bad}"
        );
    }
    assert!(f.writer.read("zones/a/b").await.unwrap().is_none());

    // The writer itself refuses too.
    let z = small_zone(1);
    let mut bad = Name::from_labels([b"a b".as_slice(), b"test"]).unwrap();
    bad.set_fqdn(true);
    let r = f.writer.create_zone(&bad, z).await;
    assert!(r.is_err());
    let r = f.client.list(PREFIX, None).await.unwrap();
    // The syncer's own node key is the only other entry.
    let ours = |k: &str| {
        k.starts_with("wf/zones/") || k.starts_with("wf/deleted/") || k.starts_with("wf/history/")
    };
    assert!(!r.entries.iter().any(|e| ours(&e.key)), "nothing written");
}

#[tokio::test]
async fn create_zone_then_edit_soa() {
    let f = start().await;
    let resp = f
        .post(
            "/zones",
            &[
                ("name", "Example.Test"),
                ("mname", "ns1"),
                ("rname", "hostmaster"),
            ],
        )
        .await;
    assert_eq!(resp.status(), 303, "{}", resp.text().await.unwrap());
    assert_eq!(f.kv_zone().await.soa.mname.to_ascii(), "ns1.example.test.");
    let (_, index) = f.kv_text().await;

    let resp = f
        .post(
            "/zones/example.test/soa",
            &[
                ("index", &index.to_string()),
                ("mname", "ns9.example.test."),
                ("rname", "ops.example.test."),
                ("refresh", "7200"),
                ("retry", "900"),
                ("expire", "1209600"),
                ("minimum", "120"),
                ("ttl", "600"),
            ],
        )
        .await;
    assert_eq!(resp.status(), 303);
    let z = f.kv_zone().await;
    assert_eq!(z.soa.mname.to_ascii(), "ns9.example.test.");
    assert_eq!(z.soa.refresh, 7200);
    assert_eq!(z.soa.ttl, 600);

    // The zones list answers from the snapshot; the page itself reads KV.
    let page = f.page("/zones/example.test").await;
    assert!(page.contains("ns9.example.test."));
}

#[tokio::test]
async fn denied_token_shows_token_message() {
    let f = start_with(FakeConsul::start_requiring_token("secret").await).await;
    let resp = f.get("/zones/example.test").await;
    assert_eq!(resp.status(), 502);
    let page = resp.text().await.unwrap();
    assert!(page.contains("Consul rejected the access token"), "{page}");
    assert!(!page.contains("changed on"));
}

#[tokio::test]
async fn consul_down_shows_paused_message() {
    let mut f = start().await;
    let index = f.seed(fixture_zone()).await;
    f.consul.stop();
    let resp = f
        .post(
            "/zones/example.test/records",
            &[
                ("index", &index.to_string()),
                ("type", "A"),
                ("name", "x"),
                ("value", "192.0.2.5"),
            ],
        )
        .await;
    assert_eq!(resp.status(), 503);
    let page = resp.text().await.unwrap();
    assert!(
        page.contains("Consul can&#39;t be reached. DNS keeps working; editing is paused.")
            || page.contains("Consul can't be reached. DNS keeps working; editing is paused."),
        "{page}"
    );
}

/// Writes the rendered zone page to `$WAYFINDER_PAGE_DUMP` (for the screenshot proof). Does
/// nothing when the variable is not set.
#[tokio::test]
async fn dump_zone_page_when_asked() {
    let Ok(path) = std::env::var("WAYFINDER_PAGE_DUMP") else {
        return;
    };
    let f = start().await;
    f.seed(fixture_zone()).await;
    std::fs::write(path, f.page("/zones/example.test").await).unwrap();
}
