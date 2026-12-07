mod support;

use std::path::{Path, PathBuf};

use support::fake_consul::FakeConsul;
use wayfinder::config::Protocol;
use wayfinder::consul::Client;
use wayfinder::import::{self, ImportError, ImportPlan};
use wayfinder::store::write::Writer;
use wayfinder::validate::Severity;

const PREFIX: &str = "wf/";

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/import")
}

/// A copy of the fixtures in a fresh folder; `fix` rewrites the example.test zone file.
fn copy_fixtures(tag: &str, fix: impl Fn(String) -> String) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wayfinder-import-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["Corefile", "db.example.test", "db.example.net"] {
        let mut text = std::fs::read_to_string(fixture_dir().join(f)).unwrap();
        if f == "db.example.test" {
            text = fix(text);
        }
        std::fs::write(dir.join(f), text).unwrap();
    }
    dir
}

fn fixed(text: String) -> String {
    text.replace(
        "alias   IN CNAME www.example.test.\nalias   IN CNAME www2.example.test.\n",
        "alias   IN A 192.0.2.10\nalias   IN A 192.0.2.11\n",
    )
}

fn setup(fake: &FakeConsul) -> (Writer, Client) {
    let client = Client::new(fake.url(), None);
    (Writer::new(client.clone(), PREFIX.into()), client)
}

async fn keys(client: &Client) -> Vec<String> {
    client
        .list(PREFIX, None)
        .await
        .unwrap()
        .entries
        .into_iter()
        .map(|e| e.key)
        .collect()
}

fn errors(plan: &ImportPlan) -> Vec<&wayfinder::validate::Issue> {
    plan.issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .collect()
}

#[test]
fn reads_all_parts() {
    let plan = import::read_corefile(&fixture_dir().join("Corefile")).unwrap();

    let names: Vec<String> = plan.zones.iter().map(|(n, _)| n.to_ascii()).collect();
    assert_eq!(names, ["example.test.", "example.net."]);
    assert_eq!(plan.zones[1].1.record_count(), 3);

    assert_eq!(plan.overrides.entries.len(), 2);
    assert_eq!(plan.overrides.entries[0].ip.to_string(), "0.0.0.0");

    let forwards = &plan.shared.forwards;
    assert_eq!(forwards.len(), 2);
    assert_eq!(forwards[0].name.to_ascii(), "lexa");
    let up = &forwards[0].upstreams[0];
    assert_eq!(up.addr.to_string(), "192.0.2.53:18853");
    assert_eq!(up.protocol, Protocol::Tls);
    assert_eq!(up.tls_name.as_deref(), Some("dns.example.test"));
    assert_eq!(forwards[1].name.to_ascii(), "consul");
    assert_eq!(forwards[1].upstreams[0].addr.to_string(), "127.0.0.1:8600");
    assert_eq!(forwards[1].upstreams[0].protocol, Protocol::Udp);

    let defaults = &plan.shared.default_upstreams;
    assert_eq!(defaults.len(), 2);
    assert_eq!(defaults[0].addr.to_string(), "198.51.100.1:853");
    assert_eq!(
        defaults[1].tls_name.as_deref(),
        Some("resolver.example.net")
    );
    assert_eq!(plan.shared.cache.max_ttl, 45);
}

#[test]
fn duplicate_cname_blocks_apply() {
    let plan = import::read_corefile(&fixture_dir().join("Corefile")).unwrap();
    let errs = errors(&plan);
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(
        errs[0].message.contains("alias.example.test"),
        "{}",
        errs[0].message
    );
    assert!(errs[0].message.contains("A records"), "{}", errs[0].message);
}

#[tokio::test]
async fn dry_run_writes_nothing() {
    let fake = FakeConsul::start().await;
    let (writer, client) = setup(&fake);
    let dir = copy_fixtures("dry", fixed);
    let plan = import::read_corefile(&dir.join("Corefile")).unwrap();
    assert!(errors(&plan).is_empty());
    assert!(!import::summary(&plan).is_empty());
    assert!(keys(&client).await.is_empty());
    // A plan with an error is refused and still writes nothing.
    let bad = import::read_corefile(&fixture_dir().join("Corefile")).unwrap();
    assert!(matches!(
        import::apply(&bad, &writer).await,
        Err(ImportError::Refused(_))
    ));
    assert!(keys(&client).await.is_empty());
}

#[tokio::test]
async fn apply_writes_all_keys() {
    let fake = FakeConsul::start().await;
    let (writer, client) = setup(&fake);
    let dir = copy_fixtures("apply", fixed);
    let plan = import::read_corefile(&dir.join("Corefile")).unwrap();
    import::apply(&plan, &writer).await.unwrap();

    let mut got = keys(&client).await;
    got.sort();
    assert_eq!(
        got,
        [
            "wf/overrides",
            "wf/shared.hcl",
            "wf/zones/example.net",
            "wf/zones/example.test"
        ]
    );
    let (shared, _) = writer.read("shared.hcl").await.unwrap().unwrap();
    let shared = String::from_utf8(shared).unwrap();
    assert!(shared.contains("lexa") && shared.contains("resolver.example.net"));
    let (hosts, _) = writer.read("overrides").await.unwrap().unwrap();
    assert!(
        String::from_utf8(hosts)
            .unwrap()
            .contains("ads.example.net")
    );
}

#[tokio::test]
async fn apply_refuses_when_keys_exist() {
    let fake = FakeConsul::start().await;
    let (writer, client) = setup(&fake);
    let dir = copy_fixtures("exist", fixed);
    let plan = import::read_corefile(&dir.join("Corefile")).unwrap();
    import::apply(&plan, &writer).await.unwrap();
    let before = client.list(PREFIX, None).await.unwrap().entries.len();

    let again = import::apply(&plan, &writer).await;
    assert!(matches!(again, Err(ImportError::Refused(_))), "{again:?}");

    // One existing key is enough, and nothing else is written.
    let fake2 = FakeConsul::start().await;
    let (writer2, client2) = setup(&fake2);
    client2
        .cas_put("wf/overrides", b"192.0.2.1 old.example.test\n", 0, 0)
        .await
        .unwrap();
    let out = import::apply(&plan, &writer2).await;
    assert!(matches!(out, Err(ImportError::Refused(_))), "{out:?}");
    assert_eq!(keys(&client2).await, ["wf/overrides"]);
    assert_eq!(
        client.list(PREFIX, None).await.unwrap().entries.len(),
        before
    );
}

#[test]
fn ignored_blocks_listed() {
    let plan = import::read_corefile(&fixture_dir().join("Corefile")).unwrap();
    for want in [
        "tls://.:853",
        ".:53",
        "reload",
        "errors",
        "debug",
        "health_check",
        "expire",
        "policy",
    ] {
        assert!(
            plan.ignored.iter().any(|i| i.contains(want)),
            "{want} missing from {:?}",
            plan.ignored
        );
    }
    let summary = import::summary(&plan);
    assert!(summary.contains("tls://.:853") && summary.contains("reload"));
    assert!(summary.contains("example.test") && summary.contains("lexa"));
}
