use std::net::{Ipv4Addr, SocketAddr};

use rustls::pki_types::CertificateDer;
use url::Url;
use wayfinder::config::{
    AuthConfig, ConsulConfig, ListenerConfig, ListenerKind, LogConfig, NodeConfig, TlsPaths,
};
use wayfinder::http::ui::Password;
use wayfinder::run::{NodeRuntime, Running};

use super::{PASS, USER, Ui};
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
    let running = NodeRuntime::start(cfg).await.unwrap();
    let der = ck.cert.der().clone();
    let ui = Ui::login(addr_of(&running, ListenerKind::Https), &der).await;
    Node {
        running,
        _dir: dir,
        der,
        ui,
    }
}
