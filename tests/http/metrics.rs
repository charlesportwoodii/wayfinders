use crate::support;

use std::net::Ipv4Addr;
use std::sync::Arc;

use arc_swap::ArcSwap;
use support::fake_consul::FakeConsul;
use support::test_dir::TestDir;
use wayfinder::config::SharedConfig;
use wayfinder::consul::Client;
use wayfinder::dns::{Snapshot, UpstreamPools};
use wayfinder::http::HttpServer;
use wayfinder::http::metrics::MetricsApp;
use wayfinder::metrics::{ClusterView, MetricsRegistry, NodeGauges};
use wayfinder::store::{LocalCopy, Syncer, Writer};
use wayfinder::tls::{CertStore, RingProvider};
use wayfinder::tokens::TokenStore;

#[tokio::test]
async fn metrics_routes_need_no_token_and_differ_by_node_label() {
    RingProvider::install();
    let fake = FakeConsul::start().await;
    let client = Client::new(fake.url(), None);
    let dir = TestDir::new();
    let snap = Arc::new(ArcSwap::from_pointee(Snapshot {
        overrides: Default::default(),
        zones: Default::default(),
        shared: SharedConfig::parse("").unwrap(),
    }));
    let sync = Arc::new(Syncer::spawn(
        client.clone(),
        "wf/".into(),
        "node-a".into(),
        LocalCopy::new(dir.0.join("local")),
        snap.clone(),
        Arc::new(|_| {}),
        Arc::new(|_: &[u8], _: &[u8]| {}),
        TokenStore::new_shared(dir.0.join("tokens.json")),
    ));
    let gauges = NodeGauges::new_shared(
        MetricsRegistry::new_shared(),
        sync,
        snap,
        CertStore::empty(),
        UpstreamPools::new(&SharedConfig::parse("").unwrap()),
    );
    let cluster = ClusterView::new_shared(
        gauges,
        Arc::new(Writer::new(client, "wf/".into())),
        "node-a".into(),
    );
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let certs = CertStore::empty();
    certs
        .install_pem(
            ck.cert.pem().as_bytes(),
            ck.signing_key.serialize_pem().as_bytes(),
        )
        .unwrap();
    let server = HttpServer::spawn(
        (Ipv4Addr::LOCALHOST, 0).into(),
        MetricsApp::router(cluster),
        certs,
    )
    .await
    .unwrap();
    let http = reqwest::Client::builder()
        .tls_certs_only([reqwest::Certificate::from_der(ck.cert.der()).unwrap()])
        .resolve("localhost", server.local_addr())
        .build()
        .unwrap();
    let url = |p: &str| format!("https://localhost:{}{p}", server.local_addr().port());
    let resp = http.get(url("/metrics")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert!(
        resp.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/plain; version=0.0.4")
    );
    let local = resp.text().await.unwrap();
    assert!(local.contains("wayfinder_build_info"));
    assert!(!local.contains("node=\""));
    let cluster = http
        .get(url("/metrics/cluster"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        cluster.contains("wayfinder_build_info{node=\"node-a\""),
        "{cluster}"
    );
    assert!(cluster.contains("wayfinder_node_last_seen_timestamp_seconds{node=\"node-a\"}"));
}
