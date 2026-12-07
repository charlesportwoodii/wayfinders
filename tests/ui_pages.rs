mod support;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use arc_swap::ArcSwap;
use async_trait::async_trait;
use hickory_proto::op::Query;
use hickory_proto::rr::Name;
use reqwest::header::{CONTENT_TYPE, COOKIE, SET_COOKIE};
use support::fake_consul::FakeConsul;
use support::fake_dns::FakeDns;
use wayfinder::config::node::{AuthConfig, ListenerKind, TlsPaths};
use wayfinder::config::shared::{CacheConfig, Protocol, SharedConfig, Upstream};
use wayfinder::consul::Client;
use wayfinder::consul::TxnOp;
use wayfinder::dns::{Engine, ForwardError, Forwarded, Forwarder, PoolId, Snapshot, UpstreamPools};
use wayfinder::http::server::{self, HttpServer};
use wayfinder::http::ui::auth::{Auth, hash_password};
use wayfinder::http::ui::{AppState, router};
use wayfinder::overrides::Overrides;
use wayfinder::store::LocalCopy;
use wayfinder::store::sync::Syncer;
use wayfinder::store::write::{SaveOutcome, Writer};
use wayfinder::tls::CertStore;
use wayfinder::zone::{self, Zone};
use wayfinder::{http, install_crypto_provider};

const USER: &str = "admin";
const PASS: &str = "correct horse battery staple";
const PREFIX: &str = "wf/";

struct NoUpstream;

#[async_trait]
impl Forwarder for NoUpstream {
    async fn forward(&self, _: &PoolId, _: &Query) -> Result<Forwarded, ForwardError> {
        Err(ForwardError::Failed("no upstream in this test".into()))
    }
}

struct TestDir(PathBuf);

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Fixture {
    _dir: TestDir,
    _server: HttpServer,
    port: u16,
    http: reqwest::Client,
    _consul: FakeConsul,
    client: Client,
    writer: Writer,
    pools: Arc<UpstreamPools>,
    cookie: String,
    csrf: String,
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn hidden(html: &str, name: &str) -> String {
    let marker = format!("name=\"{name}\" value=\"");
    let start = html
        .find(&marker)
        .unwrap_or_else(|| panic!("no {name} field in page"))
        + marker.len();
    let end = html[start..].find('"').unwrap();
    html[start..start + end].to_string()
}

fn fixture_zone() -> Zone {
    let text = std::fs::read_to_string("tests/fixtures/zones/example.test.db").unwrap();
    zone::parse("example.test.", &text).unwrap()
}

fn origin() -> Name {
    Name::from_ascii("example.test.").unwrap()
}

/// A logged-in UI over a fake Consul. `token`: the fake needs it, the UI's writer has none.
async fn start_with(consul: FakeConsul, shared: SharedConfig) -> Fixture {
    install_crypto_provider();
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "wayfinder-pages-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = TestDir(dir);
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let paths = TlsPaths {
        cert: dir.0.join("tls.crt"),
        key: dir.0.join("tls.key"),
    };
    std::fs::write(&paths.cert, ck.cert.pem()).unwrap();
    std::fs::write(&paths.key, ck.signing_key.serialize_pem()).unwrap();
    let certs = CertStore::load(&paths).unwrap();

    let snapshot = Arc::new(ArcSwap::from_pointee(Snapshot {
        overrides: Default::default(),
        zones: Default::default(),
        shared: shared.clone(),
    }));
    let engine = Arc::new(Engine::new(snapshot.clone(), Arc::new(NoUpstream)));

    let client = Client::new(consul.url(), None);
    let writer = Writer::new(client.clone(), PREFIX.into());
    let pools = UpstreamPools::new(&shared);
    let state = AppState {
        writer: Arc::new(writer.clone()),
        snapshot: snapshot.clone(),
        sync: Arc::new(Syncer::spawn(
            client.clone(),
            PREFIX.into(),
            "node-a.example.test".into(),
            LocalCopy::new(dir.0.join("local")),
            snapshot,
            Arc::new(|_| {}),
        )),
        pools: pools.clone(),
        auth: Arc::new(
            Auth::new(&AuthConfig {
                username: USER.into(),
                password_hash: hash_password(PASS).unwrap(),
            })
            .unwrap(),
        ),
        node_name: "node-a.example.test".into(),
        listeners: vec![(ListenerKind::Udp, ([127, 0, 0, 1], 5353).into())],
    };
    let app = http::app(engine).merge(router(state));
    let server = server::spawn((Ipv4Addr::LOCALHOST, 0).into(), app, certs)
        .await
        .unwrap();
    let addr: SocketAddr = server.local_addr();
    let http = reqwest::Client::builder()
        .tls_certs_only([reqwest::Certificate::from_der(ck.cert.der()).unwrap()])
        .resolve("localhost", addr)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let mut f = Fixture {
        _dir: dir,
        port: addr.port(),
        _server: server,
        http,
        _consul: consul,
        client,
        writer,
        pools,
        cookie: String::new(),
        csrf: String::new(),
    };
    login(&mut f).await;
    f
}

fn upstream(addr: &str) -> Upstream {
    Upstream {
        addr: addr.parse().unwrap(),
        protocol: Protocol::Udp,
        tls_name: None,
    }
}

fn plain_shared() -> SharedConfig {
    SharedConfig {
        forwards: vec![],
        default_upstreams: vec![upstream("198.51.100.1:53")],
        cache: CacheConfig::default(),
    }
}

/// A UI over an empty fake Consul, with shared settings saved so the syncer has no complaint.
async fn start() -> Fixture {
    let f = start_with(FakeConsul::start().await, plain_shared()).await;
    let out = f.writer.save_shared(&plain_shared(), 0).await.unwrap();
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    f
}

async fn login(f: &mut Fixture) {
    let page = f
        .http
        .get(format!("https://localhost:{}/login", f.port))
        .send()
        .await
        .unwrap();
    let pre = cookie_pair(&page, "wf_login");
    let token = hidden(&page.text().await.unwrap(), "csrf");
    let resp = f
        .http
        .post(format!("https://localhost:{}/login", f.port))
        .header(COOKIE, pre)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(format!(
            "username={}&password={}&csrf={token}",
            enc(USER),
            enc(PASS)
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 303);
    f.cookie = cookie_pair(&resp, "wf_session");
    let home = f.get("/").await;
    f.csrf = hidden(&home.text().await.unwrap(), "csrf");
}

fn cookie_pair(resp: &reqwest::Response, name: &str) -> String {
    resp.headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|c| c.starts_with(&format!("{name}=")))
        .map(|c| c.split(';').next().unwrap().to_string())
        .unwrap_or_else(|| panic!("no {name} cookie"))
}

impl Fixture {
    fn url(&self, path: &str) -> String {
        format!("https://localhost:{}{path}", self.port)
    }

    async fn get(&self, path: &str) -> reqwest::Response {
        self.http
            .get(self.url(path))
            .header(COOKIE, &self.cookie)
            .send()
            .await
            .unwrap()
    }

    async fn page(&self, path: &str) -> String {
        let r = self.get(path).await;
        assert_eq!(r.status(), 200, "GET {path}");
        r.text().await.unwrap()
    }

    /// POST a form; the session's CSRF field is added.
    async fn post(&self, path: &str, fields: &[(&str, &str)]) -> reqwest::Response {
        let mut body = format!("csrf={}", enc(&self.csrf));
        for (k, v) in fields {
            body.push_str(&format!("&{k}={}", enc(v)));
        }
        self.http
            .post(self.url(path))
            .header(COOKIE, &self.cookie)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .unwrap()
    }

    /// Put `z` in KV as `example.test`; the ModifyIndex.
    async fn seed(&self, z: Zone) -> u64 {
        let out = self.writer.create_zone(&origin(), z).await.unwrap();
        let SaveOutcome::Saved { index } = out else {
            panic!("seed failed: {out:?}")
        };
        index
    }
}

fn overrides_of(text: &str) -> Overrides {
    Overrides::parse(text).unwrap()
}

fn two_overrides() -> Overrides {
    overrides_of("192.0.2.1 a.example.net\n192.0.2.2 b.example.net # second\n")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn node_json(at: u64) -> Vec<u8> {
    format!(r#"{{"applied_index":4242,"at":{at},"version":"9.9.9"}}"#).into_bytes()
}

impl Fixture {
    async fn kv(&self, key: &str) -> Option<(String, u64)> {
        self.writer
            .read(key)
            .await
            .unwrap()
            .map(|(v, i)| (String::from_utf8(v).unwrap(), i))
    }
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

#[tokio::test]
async fn status_shows_peer_and_upstreams() {
    let shared = SharedConfig {
        forwards: vec![],
        default_upstreams: vec![
            upstream("198.51.100.1:53"),
            upstream("198.51.100.2:53"),
            upstream("198.51.100.3:53"),
            upstream("198.51.100.4:53"),
        ],
        cache: CacheConfig::default(),
    };
    let f = start_with(FakeConsul::start().await, shared.clone()).await;
    assert!(matches!(
        f.writer.save_shared(&shared, 0).await.unwrap(),
        SaveOutcome::Saved { .. }
    ));
    let now = now_ms();
    f.client
        .txn(&[
            TxnOp::Set {
                key: format!("{PREFIX}nodes/node-b.example.test"),
                value: node_json(now - 12_000),
                flags: 0,
            },
            TxnOp::Set {
                key: format!("{PREFIX}nodes/node-a.example.test"),
                value: node_json(now),
                flags: 0,
            },
        ])
        .await
        .unwrap();

    // The first sync decides "Reachable"; wait for it.
    let mut page = f.page("/status").await;
    for _ in 0..100 {
        if page.contains("Reachable") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        page = f.page("/status").await;
    }
    assert!(page.contains("node-b.example.test"), "{page}");
    assert!(page.contains("4242"), "peer applied index");
    assert!(page.contains("Last seen"));
    assert!(
        ["12 s ago", "13 s ago", "14 s ago", "15 s ago"]
            .iter()
            .any(|t| page.contains(t)),
        "{page}"
    );
    assert_eq!(
        page.matches("node-a.example.test (this node)").count(),
        1,
        "this node is not a peer"
    );
    for n in 1..=4 {
        assert!(page.contains(&format!("198.51.100.{n}:53")), "upstream {n}");
    }
    assert!(page.contains("Reachable"));
    assert!(page.contains("Applied index") && page.contains("Last sync"));
    assert!(page.contains("Listeners on this node"));
    assert!(
        page.contains("DNS over UDP") && page.contains("127.0.0.1:5353"),
        "{page}"
    );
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

/// Writes the rendered status page to `$WAYFINDER_PAGE_DUMP` (for the screenshot proof): one
/// peer, four upstreams of which one is down, and one problem. Does nothing without the variable.
#[tokio::test]
async fn dump_status_page_when_asked() {
    let Ok(path) = std::env::var("WAYFINDER_PAGE_DUMP") else {
        return;
    };
    // Three upstreams that answer and one that does not.
    let live = [
        FakeDns::start(vec![]).await,
        FakeDns::start(vec![]).await,
        FakeDns::start(vec![]).await,
    ];
    let at = |i: usize| upstream(&live[i].addr().to_string());
    let mut shared = plain_shared();
    shared.default_upstreams = vec![at(0), at(1), upstream("127.0.0.1:9")];
    shared.forwards = vec![wayfinder::config::shared::ForwardZone {
        name: Name::from_ascii("lexa.example.test").unwrap(),
        upstreams: vec![at(2)],
    }];
    let f = start_with(FakeConsul::start().await, shared.clone()).await;
    f.writer.save_shared(&shared, 0).await.unwrap();
    f.client
        .txn(&[TxnOp::Set {
            key: format!("{PREFIX}nodes/node-b.example.test"),
            value: node_json(now_ms() - 12_000),
            flags: 0,
        }])
        .await
        .unwrap();
    f.client
        .cas_put(&format!("{PREFIX}overrides"), b"not an ip address\n", 0, 0)
        .await
        .unwrap();
    let probe = f.pools.spawn_health(std::time::Duration::from_millis(100));
    let mut page = String::new();
    for _ in 0..100 {
        page = f.page("/status").await;
        if page.contains("wf/overrides") && page.matches("dot bad").count() == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    probe.abort();
    std::fs::write(path, page).unwrap();
}
