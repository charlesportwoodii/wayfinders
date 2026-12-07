use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use arc_swap::ArcSwap;
use argon2::{Argon2, PasswordVerifier};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hickory_proto::op::{Message, Query};
use hickory_proto::rr::{Name, RecordType};
use reqwest::header::{CONTENT_TYPE, COOKIE, LOCATION, SET_COOKIE};
use wayfinder::config::node::{AuthConfig, ListenerKind, TlsPaths};
use wayfinder::config::shared::{CacheConfig, SharedConfig};
use wayfinder::consul::Client;
use wayfinder::dns::{Engine, ForwardError, Forwarded, Forwarder, PoolId, Snapshot, UpstreamPools};
use wayfinder::http::server::{self, HttpServer};
use wayfinder::http::ui::auth::{Auth, hash_password};
use wayfinder::http::ui::{AppState, router};
use wayfinder::store::LocalCopy;
use wayfinder::store::sync::Syncer;
use wayfinder::store::write::Writer;
use wayfinder::tls::CertStore;
use wayfinder::{http, install_crypto_provider};

const USER: &str = "admin";
const PASS: &str = "correct horse battery staple";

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
    server: HttpServer,
    http: reqwest::Client,
}

impl Fixture {
    fn url(&self, path: &str) -> String {
        format!(
            "https://localhost:{}{path}",
            self.server.local_addr().port()
        )
    }

    fn get(&self, path: &str, cookie: Option<&str>) -> reqwest::RequestBuilder {
        with_cookie(self.http.get(self.url(path)), cookie)
    }

    fn post(&self, path: &str, cookie: Option<&str>, body: String) -> reqwest::RequestBuilder {
        with_cookie(self.http.post(self.url(path)), cookie)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body)
    }
}

fn with_cookie(b: reqwest::RequestBuilder, cookie: Option<&str>) -> reqwest::RequestBuilder {
    match cookie {
        Some(c) => b.header(COOKIE, c),
        None => b,
    }
}

async fn start() -> Fixture {
    install_crypto_provider();
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "wayfinder-ui-{}-{}",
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

    let shared = SharedConfig {
        forwards: vec![],
        default_upstreams: vec![],
        cache: CacheConfig::default(),
    };
    let snapshot = Arc::new(ArcSwap::from_pointee(Snapshot {
        overrides: Default::default(),
        zones: Default::default(),
        shared: shared.clone(),
    }));
    let engine = Arc::new(Engine::new(snapshot.clone(), Arc::new(NoUpstream)));

    // Consul is not used by these tests; a dead address only makes the syncer back off.
    let consul = Client::new("http://127.0.0.1:9/".parse().unwrap(), None);
    let state = AppState {
        writer: Arc::new(Writer::new(consul.clone(), "wf/".into())),
        snapshot: snapshot.clone(),
        sync: Arc::new(Syncer::spawn(
            consul,
            "wf/".into(),
            "node-a.example.test".into(),
            LocalCopy::new(dir.0.join("local")),
            snapshot,
            Arc::new(|_| {}),
        )),
        pools: UpstreamPools::new(&shared),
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
    Fixture {
        _dir: dir,
        server,
        http,
    }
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

fn set_cookies(resp: &reqwest::Response) -> Vec<String> {
    resp.headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect()
}

/// `name=value` of the first Set-Cookie for `name`, for sending back.
fn cookie_pair(resp: &reqwest::Response, name: &str) -> Option<String> {
    set_cookies(resp)
        .into_iter()
        .find(|c| c.starts_with(&format!("{name}=")))
        .map(|c| c.split(';').next().unwrap().to_string())
}

fn full_cookie(resp: &reqwest::Response, name: &str) -> Option<String> {
    set_cookies(resp)
        .into_iter()
        .find(|c| c.starts_with(&format!("{name}=")))
}

fn hidden_csrf(html: &str) -> String {
    let marker = "name=\"csrf\" value=\"";
    let start = html.find(marker).expect("csrf field in page") + marker.len();
    let end = html[start..].find('"').unwrap();
    html[start..start + end].to_string()
}

struct LoginPage {
    cookie: String,
    csrf: String,
}

async fn login_page(f: &Fixture) -> LoginPage {
    let resp = f.get("/login", None).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    let cookie = cookie_pair(&resp, "wf_login").expect("pre-session cookie");
    let csrf = hidden_csrf(&resp.text().await.unwrap());
    LoginPage { cookie, csrf }
}

async fn post_login(f: &Fixture, user: &str, pass: &str) -> reqwest::Response {
    let page = login_page(f).await;
    f.post(
        "/login",
        Some(&page.cookie),
        format!(
            "username={}&password={}&csrf={}",
            enc(user),
            enc(pass),
            page.csrf
        ),
    )
    .send()
    .await
    .unwrap()
}

struct Session {
    cookie: String,
    csrf: String,
}

async fn login(f: &Fixture) -> Session {
    let resp = post_login(f, USER, PASS).await;
    assert_eq!(resp.status(), 303);
    let cookie = cookie_pair(&resp, "wf_session").expect("session cookie");
    let home = f.get("/", Some(&cookie)).send().await.unwrap();
    assert_eq!(home.status(), 200);
    let csrf = hidden_csrf(&home.text().await.unwrap());
    Session { cookie, csrf }
}

#[tokio::test]
async fn login_success_sets_secure_cookie() {
    let f = start().await;
    let resp = post_login(&f, USER, PASS).await;
    assert_eq!(resp.status(), 303);
    assert_eq!(resp.headers().get(LOCATION).unwrap(), "/");
    let c = full_cookie(&resp, "wf_session").expect("session cookie");
    for attr in ["HttpOnly", "Secure", "SameSite=Strict", "Path=/"] {
        assert!(c.split("; ").any(|p| p == attr), "missing {attr} in `{c}`");
    }
    let id = c
        .split(';')
        .next()
        .unwrap()
        .trim_start_matches("wf_session=");
    // 32 random bytes in base64url without padding.
    assert_eq!(id.len(), 43, "{id}");
    assert!(
        id.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    // The one-time login cookie is cleared.
    assert!(
        full_cookie(&resp, "wf_login")
            .unwrap()
            .contains("Max-Age=0")
    );

    // The shell is served with the security headers.
    let home = f
        .get("/", Some(&format!("wf_session={id}")))
        .send()
        .await
        .unwrap();
    assert_eq!(home.status(), 200);
    let h = home.headers();
    assert_eq!(
        h.get("content-security-policy").unwrap(),
        "default-src 'self'; style-src 'self'; script-src 'self'; img-src 'self' data:; frame-ancestors 'none'"
    );
    assert_eq!(h.get("x-content-type-options").unwrap(), "nosniff");
    assert_eq!(h.get("referrer-policy").unwrap(), "same-origin");
}

#[tokio::test]
async fn login_rotates_the_session_id() {
    let f = start().await;
    let a = post_login(&f, USER, PASS).await;
    let b = post_login(&f, USER, PASS).await;
    assert_ne!(cookie_pair(&a, "wf_session"), cookie_pair(&b, "wf_session"));
}

#[tokio::test]
async fn wrong_password_rejected() {
    let f = start().await;
    let bad_pass = post_login(&f, USER, "nope").await;
    let bad_user = post_login(&f, "root", PASS).await;
    assert_eq!(bad_pass.status(), 401);
    assert_eq!(bad_user.status(), 401);
    assert!(cookie_pair(&bad_pass, "wf_session").is_none());
    assert!(cookie_pair(&bad_user, "wf_session").is_none());
    let a = bad_pass.text().await.unwrap();
    let b = bad_user.text().await.unwrap();
    assert!(a.contains("Wrong username or password."));
    // Same page for both: nothing tells which part was wrong (the csrf values differ).
    let strip = |s: &str| s.replace(&hidden_csrf(s), "");
    assert_eq!(strip(&a), strip(&b));
}

#[tokio::test]
async fn login_without_csrf_is_403() {
    let f = start().await;
    let page = login_page(&f).await;
    let body = format!("username={USER}&password={}", enc(PASS));
    let no_field = f
        .post("/login", Some(&page.cookie), body.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(no_field.status(), 403);
    let wrong = f
        .post("/login", Some(&page.cookie), format!("{body}&csrf=wrong"))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), 403);
    let no_cookie = f
        .post("/login", None, format!("{body}&csrf={}", page.csrf))
        .send()
        .await
        .unwrap();
    assert_eq!(no_cookie.status(), 403);
}

#[tokio::test]
async fn sixth_try_in_a_minute_is_429() {
    let f = start().await;
    for i in 0..5 {
        let r = post_login(&f, USER, "nope").await;
        assert_eq!(r.status(), 401, "try {i}");
    }
    // Even the right password is refused once the limit is hit.
    let r = post_login(&f, USER, PASS).await;
    assert_eq!(r.status(), 429);
    assert!(cookie_pair(&r, "wf_session").is_none());
}

#[tokio::test]
async fn protected_page_redirects_to_login() {
    let f = start().await;
    for cookie in [None, Some("wf_session=not-a-session")] {
        let r = f.get("/", cookie).send().await.unwrap();
        assert_eq!(r.status(), 303);
        assert_eq!(r.headers().get(LOCATION).unwrap(), "/login");
    }
    let r = f
        .post("/logout", None, "csrf=x".into())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers().get(LOCATION).unwrap(), "/login");
}

#[tokio::test]
async fn post_without_csrf_is_403() {
    let f = start().await;
    let s = login(&f).await;
    let none = f
        .post("/logout", Some(&s.cookie), String::new())
        .send()
        .await
        .unwrap();
    assert_eq!(none.status(), 403);
    let wrong = f
        .post("/logout", Some(&s.cookie), "csrf=AAAA".into())
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), 403);
    // The login CSRF token is not valid for a session.
    let page = login_page(&f).await;
    let other = f
        .post("/logout", Some(&s.cookie), format!("csrf={}", page.csrf))
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), 403);
    // The session survived the refused posts.
    assert_eq!(
        f.get("/", Some(&s.cookie)).send().await.unwrap().status(),
        200
    );
}

#[tokio::test]
async fn logout_clears_session() {
    let f = start().await;
    let s = login(&f).await;
    let r = f
        .post("/logout", Some(&s.cookie), format!("csrf={}", s.csrf))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers().get(LOCATION).unwrap(), "/login");
    let c = full_cookie(&r, "wf_session").expect("cleared cookie");
    assert!(c.starts_with("wf_session=;"), "{c}");
    assert!(c.contains("Max-Age=0"));
    // The old id is dead on the server too.
    let again = f.get("/", Some(&s.cookie)).send().await.unwrap();
    assert_eq!(again.status(), 303);
    assert_eq!(again.headers().get(LOCATION).unwrap(), "/login");
}

#[tokio::test]
async fn doh_still_needs_no_login() {
    let f = start().await;
    let mut m = Message::query();
    m.metadata.id = 0;
    m.add_query(Query::query(
        Name::from_ascii("www.example.test.").unwrap(),
        RecordType::A,
    ));
    let q = URL_SAFE_NO_PAD.encode(m.to_vec().unwrap());
    let r = f
        .get(&format!("/dns-query?dns={q}"), None)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers().get(CONTENT_TYPE).unwrap(),
        "application/dns-message"
    );
    assert!(r.headers().get("content-security-policy").is_none());
    let h = f.get("/healthz", None).send().await.unwrap();
    assert_eq!(h.status(), 200);
}

#[tokio::test]
async fn assets_are_served_with_types_and_cache() {
    let f = start().await;
    for (path, ctype) in [
        ("/assets/style.css", "text/css"),
        ("/assets/htmx.min.js", "text/javascript"),
    ] {
        let r = f.get(path, None).send().await.unwrap();
        assert_eq!(r.status(), 200, "{path}");
        assert!(
            r.headers()
                .get(CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(ctype),
            "{path}"
        );
        assert!(
            r.headers()
                .get("cache-control")
                .unwrap()
                .to_str()
                .unwrap()
                .contains("max-age=31536000"),
            "{path}"
        );
        assert!(!r.bytes().await.unwrap().is_empty());
    }
    let r = f
        .get("/assets/fonts/nope.woff2", None)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
}

#[test]
fn hash_password_output_verifies() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_wayfinder"))
        .arg("hash-password")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"s3cret pass\r\n")
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let hash = String::from_utf8(out.stdout).unwrap();
    let hash = hash.trim();
    assert!(hash.starts_with("$argon2id$"), "{hash}");
    assert!(
        Argon2::default()
            .verify_password(b"s3cret pass", hash)
            .is_ok()
    );
    assert!(Argon2::default().verify_password(b"other", hash).is_err());
}
