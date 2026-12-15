use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use rustls::pki_types::CertificateDer;
use url::Url;
use wayfinder::acme::AcmeTiming;
use wayfinder::config::{
    AcmeConfig, AuthConfig, CloudflareConfig, ConsulConfig, ListenerConfig, ListenerKind,
    LogConfig, NodeConfig,
};
use wayfinder::http::ui::Password;
use wayfinder::run::{NodeRuntime, Running, RuntimeUrls};
use wayfinder::store::TlsCopy;

use super::{PASS, USER, Ui};
use crate::fake_acme::FakeAcme;
use crate::fake_cloudflare::FakeCloudflare;
use crate::test_dir::TestDir;

pub struct Node {
    pub running: Running,
    pub _dir: TestDir,
    pub der: CertificateDer<'static>,
    pub ui: Ui,
}

pub fn addr_of(running: &Running, kind: ListenerKind) -> SocketAddr {
    running
        .local_addrs()
        .into_iter()
        .find(|(k, _)| *k == kind)
        .unwrap()
        .1
}

pub async fn start_node(name: &str, consul: Url) -> Node {
    start_with(name, consul, None, RuntimeUrls::default()).await
}

/// A node with an `acme` block, using the fake ACME server and the fake Cloudflare, and fast
/// renewal timings.
pub async fn start_acme_node(
    name: &str,
    consul: Url,
    acme: &FakeAcme,
    cloudflare: &FakeCloudflare,
) -> Node {
    let cfg = AcmeConfig {
        domains: vec!["dns.example.test".into()],
        email: "admin@example.test".into(),
        directory: acme.directory(),
        cloudflare: CloudflareConfig {
            api_token: "token-1".into(),
        },
    };
    let urls = RuntimeUrls {
        cloudflare_api: cloudflare.api_base(),
        doh: cloudflare.doh_url(),
        acme_roots: Some(vec![acme.ca_der()]),
        timing: AcmeTiming {
            first_check_max: Duration::from_millis(200),
            check_every: Duration::from_secs(1),
            check_jitter_max: Duration::from_millis(100),
            session_renew_every: Duration::from_millis(200),
            lock_delay: Duration::ZERO,
            backoff_start: Duration::from_secs(1),
            backoff_max: Duration::from_secs(2),
            propagation_timeout: Duration::from_secs(5),
            propagation_every: Duration::from_millis(50),
            ..AcmeTiming::default()
        },
    };
    start_with(name, consul, Some(cfg), urls).await
}

/// The leaf certificate a node's DoT listener presents for `dns.example.test`, trusting only
/// `root`; `None` when the handshake fails.
pub async fn dot_leaf(node: &Node, root: &CertificateDer<'static>) -> Option<Vec<u8>> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(root.clone()).ok()?;
    let client = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect(addr_of(&node.running, ListenerKind::Dot))
        .await
        .ok()?;
    let name = rustls::pki_types::ServerName::try_from("dns.example.test").ok()?;
    let tls = tokio_rustls::TlsConnector::from(std::sync::Arc::new(client))
        .connect(name, tcp)
        .await
        .ok()?;
    Some(tls.get_ref().1.peer_certificates()?[0].to_vec())
}

async fn start_with(name: &str, consul: Url, acme: Option<AcmeConfig>, urls: RuntimeUrls) -> Node {
    let dir = TestDir::new();
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    TlsCopy::new(&dir.0.join("data"))
        .save(
            ck.cert.pem().as_bytes(),
            ck.signing_key.serialize_pem().as_bytes(),
        )
        .unwrap();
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
        acme,
        auth: AuthConfig {
            username: USER.into(),
            password_hash: Password::hash(PASS).unwrap(),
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
    wayfinder::tls::RingProvider::install();
    let running = NodeRuntime::start_with(cfg, urls).await.unwrap();
    let der = ck.cert.der().clone();
    let ui = Ui::login(addr_of(&running, ListenerKind::Https), &der).await;
    Node {
        running,
        _dir: dir,
        der,
        ui,
    }
}
