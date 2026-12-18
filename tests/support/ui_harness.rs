use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use arc_swap::ArcSwap;
use hickory_proto::rr::Name;
use reqwest::header::{CONTENT_TYPE, COOKIE, SET_COOKIE};
use wayfinder::config::{AuthConfig, CacheConfig, ListenerKind, Protocol, SharedConfig, Upstream};
use wayfinder::consul::Client;
use wayfinder::dns::{Engine, Snapshot, UpstreamPools};
use wayfinder::http::ui::{AppState, Auth, Password, UiApp};
use wayfinder::http::{HttpApp, HttpServer};
use wayfinder::store::{LocalCopy, SaveOutcome, Syncer, Writer};
use wayfinder::tls::{CertStore, RingProvider};
use wayfinder::zone::Zone;

use super::fake_consul::FakeConsul;
use super::no_upstream::NoUpstream;
use super::test_dir::TestDir;

pub const USER: &str = "admin";
pub const PASS: &str = "correct horse battery staple";
pub const PREFIX: &str = "wf/";

/// Percent-encode a form value.
pub fn enc(s: &str) -> String {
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

/// The `value` of the hidden input `name` in a page.
pub fn hidden(html: &str, name: &str) -> String {
    let marker = format!("name=\"{name}\" value=\"");
    let start = html
        .find(&marker)
        .unwrap_or_else(|| panic!("no {name} field in page"))
        + marker.len();
    let end = html[start..].find('"').unwrap();
    html[start..start + end].to_string()
}

/// The UI and DoH over TLS on an ephemeral port, in front of a fake Consul.
pub struct UiHarness {
    _dir: TestDir,
    _server: HttpServer,
    pub port: u16,
    pub http: reqwest::Client,
    pub consul: FakeConsul,
    pub client: Client,
    pub writer: Writer,
    pub pools: Arc<UpstreamPools>,
    /// What the Status page reports as this node's certificate.
    pub certs: Arc<CertStore>,
    pub cookie: String,
    pub csrf: String,
}

impl UiHarness {
    /// Shared settings with no forwards and no upstreams.
    pub fn empty_shared() -> SharedConfig {
        SharedConfig {
            forwards: vec![],
            default_upstreams: vec![],
            cache: CacheConfig::default(),
        }
    }

    /// A UDP upstream at `addr`.
    pub fn upstream(addr: &str) -> Upstream {
        Upstream {
            addr: addr.parse().unwrap(),
            protocol: Protocol::Udp,
            tls_name: None,
        }
    }

    /// Shared settings with one default upstream and no forwards.
    pub fn plain_shared() -> SharedConfig {
        SharedConfig {
            forwards: vec![],
            default_upstreams: vec![Self::upstream("198.51.100.1:53")],
            cache: CacheConfig::default(),
        }
    }

    /// A logged-in UI over an empty fake Consul, with shared settings saved so the syncer has no
    /// complaint.
    pub async fn start_plain() -> UiHarness {
        let f = UiHarness::start_with(FakeConsul::start().await, Self::plain_shared()).await;
        let out = f
            .writer
            .save_shared(&Self::plain_shared(), 0)
            .await
            .unwrap();
        assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
        f
    }

    /// The text and ModifyIndex stored under `key`.
    pub async fn kv(&self, key: &str) -> Option<(String, u64)> {
        self.writer
            .read(key)
            .await
            .unwrap()
            .map(|(v, i)| (String::from_utf8(v).unwrap(), i))
    }

    /// A UI that nobody is logged in to.
    pub async fn new(consul: FakeConsul, shared: SharedConfig) -> UiHarness {
        RingProvider::install();
        let dir = TestDir::new();
        let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
        let certs = CertStore::empty();
        certs
            .install_pem(
                ck.cert.pem().as_bytes(),
                ck.signing_key.serialize_pem().as_bytes(),
            )
            .unwrap();

        let snapshot = Arc::new(ArcSwap::from_pointee(Snapshot {
            overrides: Default::default(),
            zones: Default::default(),
            shared: shared.clone(),
        }));
        let engine = Arc::new(Engine::new(snapshot.clone(), Arc::new(NoUpstream)));

        let client = Client::new(consul.url(), None);
        let writer = Writer::new(client.clone(), PREFIX.into());
        let pools = UpstreamPools::new(&shared);
        let status_certs = CertStore::empty();
        let tokens = wayfinder::tokens::TokenStore::new_shared(dir.0.join("tokens.json"));
        let sync = Arc::new(Syncer::spawn(
            client.clone(),
            PREFIX.into(),
            "node-a.example.test".into(),
            LocalCopy::new(dir.0.join("local")),
            snapshot.clone(),
            Arc::new(|_| {}),
            Arc::new(|_: &[u8], _: &[u8]| {}),
            tokens.clone(),
        ));
        let metrics = wayfinder::metrics::MetricsRegistry::new_shared();
        let cluster = wayfinder::metrics::ClusterView::new_shared(
            wayfinder::metrics::NodeGauges::new_shared(
                metrics.clone(),
                sync.clone(),
                snapshot.clone(),
                status_certs.clone(),
                pools.clone(),
            ),
            Arc::new(writer.clone()),
            "node-a.example.test".into(),
        );
        let state = AppState {
            writer: Arc::new(writer.clone()),
            snapshot: snapshot.clone(),
            sync,
            tokens,
            token_writer: Arc::new(wayfinder::tokens::TokenWriter::new(
                client.clone(),
                PREFIX.into(),
            )),
            pools: pools.clone(),
            auth: Arc::new(
                Auth::new(&AuthConfig {
                    username: USER.into(),
                    password_hash: Password::hash(PASS).unwrap(),
                })
                .unwrap(),
            ),
            node_name: "node-a.example.test".into(),
            listeners: vec![(ListenerKind::Udp, ([127, 0, 0, 1], 5353).into())],
            certs: status_certs.clone(),
            acme: None,
            cluster,
        };
        let app = HttpApp::router(engine, metrics).merge(UiApp::router(state));
        let server = HttpServer::spawn((Ipv4Addr::LOCALHOST, 0).into(), app, certs)
            .await
            .unwrap();
        let addr: SocketAddr = server.local_addr();
        let http = reqwest::Client::builder()
            .tls_certs_only([reqwest::Certificate::from_der(ck.cert.der()).unwrap()])
            .resolve("localhost", addr)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        UiHarness {
            _dir: dir,
            port: addr.port(),
            _server: server,
            http,
            consul,
            client,
            writer,
            pools,
            certs: status_certs,
            cookie: String::new(),
            csrf: String::new(),
        }
    }

    /// A logged-in UI.
    pub async fn start_with(consul: FakeConsul, shared: SharedConfig) -> UiHarness {
        let mut f = UiHarness::new(consul, shared).await;
        f.login().await;
        f
    }

    /// Sign in as the test user and keep the session cookie and its CSRF token.
    pub async fn login(&mut self) {
        let page = self
            .http
            .get(format!("https://localhost:{}/login", self.port))
            .send()
            .await
            .unwrap();
        let pre = Self::cookie_pair(&page, "wf_login");
        let token = hidden(&page.text().await.unwrap(), "csrf");
        let resp = self
            .http
            .post(format!("https://localhost:{}/login", self.port))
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
        self.cookie = Self::cookie_pair(&resp, "wf_session");
        let home = self.get("/").await;
        self.csrf = hidden(&home.text().await.unwrap(), "csrf");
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

    pub fn url(&self, path: &str) -> String {
        format!("https://localhost:{}{path}", self.port)
    }

    pub async fn get(&self, path: &str) -> reqwest::Response {
        self.http
            .get(self.url(path))
            .header(COOKIE, &self.cookie)
            .send()
            .await
            .unwrap()
    }

    pub async fn page(&self, path: &str) -> String {
        let r = self.get(path).await;
        assert_eq!(r.status(), 200, "GET {path}");
        r.text().await.unwrap()
    }

    /// POST a form; the session's CSRF field is added.
    pub async fn post(&self, path: &str, fields: &[(&str, &str)]) -> reqwest::Response {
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

    /// GET with a cookie of the caller's choosing, or none.
    pub fn get_as(&self, path: &str, cookie: Option<&str>) -> reqwest::RequestBuilder {
        Self::with_cookie(self.http.get(self.url(path)), cookie)
    }

    /// POST a raw form body with a cookie of the caller's choosing, or none.
    pub fn post_as(
        &self,
        path: &str,
        cookie: Option<&str>,
        body: String,
    ) -> reqwest::RequestBuilder {
        Self::with_cookie(self.http.post(self.url(path)), cookie)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body)
    }

    fn with_cookie(b: reqwest::RequestBuilder, cookie: Option<&str>) -> reqwest::RequestBuilder {
        match cookie {
            Some(c) => b.header(COOKIE, c),
            None => b,
        }
    }

    /// Put `z` in KV as `example.test`; the ModifyIndex.
    pub async fn seed(&self, z: Zone) -> u64 {
        let origin = Name::from_ascii("example.test.").unwrap();
        let out = self.writer.create_zone(&origin, z).await.unwrap();
        let SaveOutcome::Saved { index } = out else {
            panic!("seed failed: {out:?}")
        };
        index
    }
}
