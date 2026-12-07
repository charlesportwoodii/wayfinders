//! End-to-end: two full nodes (`run::start`) on one Consul, driven through the real UI over HTTPS
//! and queried on every DNS transport. With `WAYFINDER_CONSUL_BIN` set, a real `consul agent -dev`
//! replaces the fake.

mod support;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::StreamExt;
use hickory_proto::op::{Message, Query};
use hickory_proto::rr::{Name, RData, RecordType};
use hickory_server::net::h3::H3ClientStream;
use hickory_server::net::quic::QuicClientStream;
use hickory_server::net::xfer::DnsRequestSender;
use reqwest::header::{CONTENT_TYPE, COOKIE, SET_COOKIE};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use support::fake_consul::FakeConsul;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::Instant;
use tokio_rustls::TlsConnector;
use url::Url;
use wayfinder::config::node::{
    AuthConfig, ConsulConfig, ListenerConfig, ListenerKind, LogConfig, NodeConfig, TlsPaths,
};
use wayfinder::http::ui::auth::hash_password;
use wayfinder::run::{self, Running};

const USER: &str = "admin";
const PASS: &str = "correct horse battery staple";
/// How long an edit on one node may take to be served by the other.
const PROPAGATION: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(25);
const CONFLICT_TEXT: &str = "This zone changed on another node while you were editing";

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> TestDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "wayfinder-e2e-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TestDir(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---------------------------------------------------------------- Consul

enum Consul {
    Fake(FakeConsul),
    Real { child: Child, url: Url },
}

fn free_port() -> u16 {
    std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

impl Consul {
    async fn start() -> Consul {
        let Ok(bin) = std::env::var("WAYFINDER_CONSUL_BIN") else {
            return Consul::Fake(FakeConsul::start().await);
        };
        let http = free_port();
        let child = Command::new(bin)
            .args([
                "agent",
                "-dev",
                "-bind=127.0.0.1",
                "-client=127.0.0.1",
                "-node=wayfinder-e2e",
                "-dns-port=-1",
                "-https-port=-1",
                "-grpc-port=-1",
                "-grpc-tls-port=-1",
            ])
            .arg(format!("-http-port={http}"))
            .arg(format!("-server-port={}", free_port()))
            .arg(format!("-serf-lan-port={}", free_port()))
            .arg(format!("-serf-wan-port={}", free_port()))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("cannot start the consul binary");
        let url = Url::parse(&format!("http://127.0.0.1:{http}")).unwrap();
        let consul = Consul::Real {
            child,
            url: url.clone(),
        };
        // Wait until a leader is elected.
        let probe = reqwest::Client::new();
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(r) = probe.get(format!("{url}v1/status/leader")).send().await
                && let Ok(t) = r.text().await
                && t.contains(':')
            {
                break;
            }
            assert!(Instant::now() < end, "consul did not become ready");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        consul
    }

    fn url(&self) -> Url {
        match self {
            Consul::Fake(f) => f.url(),
            Consul::Real { url, .. } => url.clone(),
        }
    }

    fn stop(&mut self) {
        match self {
            Consul::Fake(f) => f.stop(),
            Consul::Real { child, .. } => {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

impl Drop for Consul {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---------------------------------------------------------------- Node

struct Node {
    running: Running,
    _dir: TestDir,
    der: CertificateDer<'static>,
    ui: Ui,
}

fn addr_of(running: &Running, kind: ListenerKind) -> SocketAddr {
    running
        .local_addrs()
        .into_iter()
        .find(|(k, _)| *k == kind)
        .unwrap()
        .1
}

async fn start_node(name: &str, consul: Url) -> Node {
    let dir = TestDir::new();
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let tls = TlsPaths {
        cert: dir.0.join("tls.crt"),
        key: dir.0.join("tls.key"),
    };
    std::fs::write(&tls.cert, ck.cert.pem()).unwrap();
    std::fs::write(&tls.key, ck.signing_key.serialize_pem()).unwrap();
    let cfg = NodeConfig {
        node_name: name.into(),
        listeners: [
            ListenerKind::Udp,
            ListenerKind::Tcp,
            ListenerKind::Dot,
            ListenerKind::Doq,
            ListenerKind::DohH3,
            ListenerKind::Https,
        ]
        .into_iter()
        .map(|kind| ListenerConfig {
            addr: (Ipv4Addr::LOCALHOST, 0).into(),
            kind,
        })
        .collect(),
        tls,
        auth: AuthConfig {
            username: USER.into(),
            password_hash: hash_password(PASS).unwrap(),
        },
        consul: ConsulConfig {
            address: consul,
            token: None,
            prefix: "wf/".into(),
        },
        data_dir: dir.0.join("data"),
        log: LogConfig {
            level: "info".into(),
            query_log: false,
        },
    };
    wayfinder::install_crypto_provider();
    let running = run::start(cfg).await.unwrap();
    let der = ck.cert.der().clone();
    let ui = Ui::login(addr_of(&running, ListenerKind::Https), &der).await;
    Node {
        running,
        _dir: dir,
        der,
        ui,
    }
}

// ---------------------------------------------------------------- UI client

struct Ui {
    http: reqwest::Client,
    port: u16,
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

fn cookie_pair(resp: &reqwest::Response, name: &str) -> String {
    resp.headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|c| c.starts_with(&format!("{name}=")))
        .map(|c| c.split(';').next().unwrap().to_string())
        .unwrap_or_else(|| panic!("no {name} cookie"))
}

impl Ui {
    async fn login(addr: SocketAddr, der: &CertificateDer<'static>) -> Ui {
        let http = reqwest::Client::builder()
            .tls_certs_only([reqwest::Certificate::from_der(der).unwrap()])
            .resolve("localhost", addr)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let mut ui = Ui {
            http,
            port: addr.port(),
            cookie: String::new(),
            csrf: String::new(),
        };
        let page = ui.http.get(ui.url("/login")).send().await.unwrap();
        let pre = cookie_pair(&page, "wf_login");
        let token = hidden(&page.text().await.unwrap(), "csrf");
        let resp = ui
            .http
            .post(ui.url("/login"))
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
        assert_eq!(resp.status(), 303, "login");
        ui.cookie = cookie_pair(&resp, "wf_session");
        let home = ui.get("/").await.text().await.unwrap();
        ui.csrf = hidden(&home, "csrf");
        ui
    }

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

    /// POST a form with the session's CSRF field added.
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

    async fn create_zone(&self) {
        let resp = self
            .post(
                "/zones",
                &[
                    ("name", "example.test"),
                    ("mname", "ns1.example.test."),
                    ("rname", "hostmaster.example.test."),
                ],
            )
            .await;
        assert_eq!(resp.status(), 303, "create zone");
    }

    async fn zone_index(&self) -> String {
        hidden(&self.page("/zones/example.test").await, "index")
    }

    async fn add_a(&self, name: &str, ip: &str) {
        let index = self.zone_index().await;
        let resp = self
            .post(
                "/zones/example.test/records",
                &[
                    ("index", &index),
                    ("type", "A"),
                    ("name", name),
                    ("value", ip),
                    ("ttl", ""),
                    ("note", ""),
                ],
            )
            .await;
        assert_eq!(resp.status(), 303, "add record");
    }

    /// The record index whose edit form is for `name`, and that form's page.
    async fn find_record(&self, name: &str) -> (usize, String) {
        for i in 0..20 {
            let page = self.page(&format!("/zones/example.test?edit={i}")).await;
            if page.contains(&format!("name=\"name\" value=\"{name}\"")) {
                return (i, page);
            }
        }
        panic!("no record {name} in the zone");
    }

    /// Submit the edit form of record `i` (name `www`, type A) with `index` and a new address.
    async fn edit_a(&self, i: usize, index: &str, ip: &str) -> reqwest::Response {
        self.post(
            &format!("/zones/example.test/records/{i}"),
            &[
                ("index", index),
                ("type", "A"),
                ("name", "www"),
                ("value", ip),
                ("ttl", ""),
                ("note", ""),
            ],
        )
        .await
    }
}

// ---------------------------------------------------------------- DNS clients

#[derive(Clone, Copy, Debug)]
enum Transport {
    Udp,
    Tcp,
    Dot,
    Doq,
    Doh,
    DohH3,
}

const ALL: [Transport; 6] = [
    Transport::Udp,
    Transport::Tcp,
    Transport::Dot,
    Transport::Doq,
    Transport::Doh,
    Transport::DohH3,
];

fn query(name: &str) -> Message {
    let mut m = Message::query();
    m.metadata.id = 0; // DoQ and DoH need id 0
    m.metadata.recursion_desired = true;
    m.add_query(Query::query(Name::from_ascii(name).unwrap(), RecordType::A));
    m
}

fn client_config(der: &CertificateDer<'static>) -> ClientConfig {
    let mut roots = RootCertStore::empty();
    roots.add(der.clone()).unwrap();
    ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

async fn framed_exchange<S: AsyncReadExt + AsyncWriteExt + Unpin>(
    s: &mut S,
    m: &Message,
) -> Message {
    let bytes = m.to_vec().unwrap();
    s.write_all(&(bytes.len() as u16).to_be_bytes())
        .await
        .unwrap();
    s.write_all(&bytes).await.unwrap();
    s.flush().await.unwrap();
    let mut len = [0u8; 2];
    s.read_exact(&mut len).await.unwrap();
    let mut buf = vec![0u8; u16::from_be_bytes(len) as usize];
    s.read_exact(&mut buf).await.unwrap();
    Message::from_vec(&buf).unwrap()
}

/// One query on one transport; the first A answer, or `None` when there is none.
async fn ask(node: &Node, t: Transport, name: &str) -> Option<Ipv4Addr> {
    let q = query(name);
    let reply = match t {
        Transport::Udp => {
            let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            sock.send_to(
                &q.to_vec().unwrap(),
                addr_of(&node.running, ListenerKind::Udp),
            )
            .await
            .unwrap();
            let mut buf = vec![0u8; 4096];
            let (n, _) = sock.recv_from(&mut buf).await.unwrap();
            Message::from_vec(&buf[..n]).unwrap()
        }
        Transport::Tcp => {
            let mut tcp = TcpStream::connect(addr_of(&node.running, ListenerKind::Tcp))
                .await
                .unwrap();
            framed_exchange(&mut tcp, &q).await
        }
        Transport::Dot => {
            let tcp = TcpStream::connect(addr_of(&node.running, ListenerKind::Dot))
                .await
                .unwrap();
            let mut tls = TlsConnector::from(Arc::new(client_config(&node.der)))
                .connect(ServerName::try_from("localhost").unwrap(), tcp)
                .await
                .unwrap();
            framed_exchange(&mut tls, &q).await
        }
        Transport::Doq => {
            let mut stream = QuicClientStream::builder()
                .crypto_config(client_config(&node.der))
                .build(
                    addr_of(&node.running, ListenerKind::Doq),
                    Arc::from("localhost"),
                )
                .await
                .unwrap();
            stream
                .send_message(q.into())
                .next()
                .await
                .unwrap()
                .unwrap()
                .into()
        }
        Transport::DohH3 => {
            let mut stream = H3ClientStream::builder()
                .crypto_config(client_config(&node.der))
                .build(
                    addr_of(&node.running, ListenerKind::DohH3),
                    Arc::from("localhost"),
                    Arc::from("/dns-query"),
                )
                .await
                .unwrap();
            stream
                .send_message(q.into())
                .next()
                .await
                .unwrap()
                .unwrap()
                .into()
        }
        Transport::Doh => {
            let enc = URL_SAFE_NO_PAD.encode(q.to_vec().unwrap());
            let resp = node
                .ui
                .http
                .get(node.ui.url(&format!("/dns-query?dns={enc}")))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200, "DoH status");
            Message::from_vec(&resp.bytes().await.unwrap()).unwrap()
        }
    };
    reply.answers.iter().find_map(|r| match &r.data {
        RData::A(a) => Some(a.0),
        _ => None,
    })
}

/// Poll until `node` answers `name` with `want` on transport `t`, or `deadline` passes.
async fn wait_for(node: &Node, t: Transport, name: &str, want: Ipv4Addr, deadline: Instant) {
    let mut last = None;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if let Ok(got) = tokio::time::timeout(left, ask(node, t, name)).await {
            if got == Some(want) {
                return;
            }
            last = got;
        }
        assert!(
            Instant::now() < deadline,
            "{t:?} did not answer {name} with {want} in time (last answer: {last:?})"
        );
        tokio::time::sleep(POLL).await;
    }
}

async fn wait_all_transports(node: &Node, name: &str, want: Ipv4Addr, within: Duration) {
    let deadline = Instant::now() + within;
    for t in ALL {
        wait_for(node, t, name, want, deadline).await;
    }
}

async fn two_nodes(consul: &Consul) -> (Node, Node) {
    let a = start_node("node-a.example.test", consul.url()).await;
    let b = start_node("node-b.example.test", consul.url()).await;
    (a, b)
}

// ---------------------------------------------------------------- Tests

#[tokio::test]
async fn e2e_edit_on_a_answers_on_b() {
    let consul = Consul::start().await;
    let (a, b) = two_nodes(&consul).await;

    a.ui.create_zone().await;
    a.ui.add_a("grafana", "192.0.2.50").await;
    let ip = Ipv4Addr::new(192, 0, 2, 50);
    // Every transport on B, then on A itself, within the 2 s budget (time starts at the save).
    wait_all_transports(&b, "grafana.example.test.", ip, PROPAGATION).await;
    wait_all_transports(&a, "grafana.example.test.", ip, PROPAGATION).await;

    // A second edit, so the check is not only about a first load.
    a.ui.add_a("loki", "192.0.2.51").await;
    wait_all_transports(
        &b,
        "loki.example.test.",
        Ipv4Addr::new(192, 0, 2, 51),
        PROPAGATION,
    )
    .await;

    a.running.shutdown().await;
    b.running.shutdown().await;
}

#[tokio::test]
async fn e2e_consul_down_both_keep_answering() {
    let mut consul = Consul::start().await;
    let (a, b) = two_nodes(&consul).await;

    a.ui.create_zone().await;
    a.ui.add_a("grafana", "192.0.2.50").await;
    let ip = Ipv4Addr::new(192, 0, 2, 50);
    wait_all_transports(&a, "grafana.example.test.", ip, PROPAGATION).await;
    wait_all_transports(&b, "grafana.example.test.", ip, PROPAGATION).await;

    consul.stop();

    // Both UIs report Consul as unreachable once the change feed fails.
    for node in [&a, &b] {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            let status = node.ui.page("/status").await;
            if status.contains("Consul unreachable") {
                break;
            }
            assert!(
                Instant::now() < end,
                "status never showed Consul unreachable"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    // DNS keeps answering the record synced before.
    for node in [&a, &b] {
        for t in [Transport::Udp, Transport::Tcp] {
            let got = ask(node, t, "grafana.example.test.").await;
            assert_eq!(got, Some(ip), "{t:?} after Consul stopped");
        }
    }

    a.running.shutdown().await;
    b.running.shutdown().await;
}

#[tokio::test]
async fn e2e_conflicting_edits_one_wins_other_told() {
    let consul = Consul::start().await;
    let (a, b) = two_nodes(&consul).await;

    a.ui.create_zone().await;
    a.ui.add_a("www", "192.0.2.10").await;
    let start = Ipv4Addr::new(192, 0, 2, 10);
    wait_all_transports(&b, "www.example.test.", start, PROPAGATION).await;

    // Both edit forms are rendered from the same version of the zone.
    let (i, form_a) = a.ui.find_record("www").await;
    let (j, form_b) = b.ui.find_record("www").await;
    assert_eq!(i, j);
    assert!(form_a.contains("192.0.2.10") && form_b.contains("192.0.2.10"));
    let index = hidden(&form_a, "index");
    assert_eq!(
        hidden(&form_b, "index"),
        index,
        "same ModifyIndex on both nodes"
    );

    let (ra, rb) = tokio::join!(
        a.ui.edit_a(i, &index, "192.0.2.77"),
        b.ui.edit_a(i, &index, "192.0.2.88"),
    );
    let (sa, sb) = (ra.status().as_u16(), rb.status().as_u16());
    let (winner, loser, loser_resp, win_ip, lose_ip) = match (sa, sb) {
        (303, 409) => ("A", "B", rb, "192.0.2.77", "192.0.2.88"),
        (409, 303) => ("B", "A", ra, "192.0.2.88", "192.0.2.77"),
        other => panic!("exactly one edit must save and the other conflict, got {other:?}"),
    };
    let page = loser_resp.text().await.unwrap();
    assert!(
        page.contains(CONFLICT_TEXT),
        "node {loser} must show the conflict: {page}"
    );
    assert!(page.contains("Nothing was overwritten"));

    // Both nodes converge on the winner's value, and the loser's value is not served.
    let want: Ipv4Addr = win_ip.parse().unwrap();
    for node in [&a, &b] {
        let deadline = Instant::now() + PROPAGATION;
        wait_for(node, Transport::Udp, "www.example.test.", want, deadline).await;
    }
    for node in [&a, &b] {
        let got = ask(node, Transport::Udp, "www.example.test.").await;
        assert_eq!(got, Some(want), "winner was node {winner}, not {lose_ip}");
    }

    a.running.shutdown().await;
    b.running.shutdown().await;
}
