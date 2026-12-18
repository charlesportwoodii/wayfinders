use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use reqwest::header::AUTHORIZATION;
use serde_json::Value;
use wayfinder::config::SharedConfig;
use wayfinder::consul::Client;
use wayfinder::dns::{SharedSnapshot, Snapshot};
use wayfinder::http::HttpServer;
use wayfinder::http::api::{ApiApp, ApiState, FailLimiter};
use wayfinder::store::{LocalCopy, SyncHandle, SyncOptions, Syncer, Writer};
use wayfinder::tls::{CertStore, RingProvider};
use wayfinder::tokens::{Scope, ScopeSet, TokenStore, TokenWriter};

use super::fake_consul::FakeConsul;
use super::test_dir::TestDir;

pub const PREFIX: &str = "wf/";

/// An API server on a free port, backed by a fake Consul and a running syncer.
pub struct ApiHarness {
    _dir: TestDir,
    _server: HttpServer,
    pub port: u16,
    pub http: reqwest::Client,
    pub consul: FakeConsul,
    pub writer: Writer,
    pub snapshot: SharedSnapshot,
    pub client: Client,
    pub tokens: Arc<TokenStore>,
    _sync: Arc<SyncHandle>,
    pub metrics: Arc<wayfinder::metrics::MetricsRegistry>,
}

impl ApiHarness {
    pub async fn start() -> ApiHarness {
        Self::start_with(FailLimiter::new()).await
    }

    pub async fn start_with(limiter: FailLimiter) -> ApiHarness {
        RingProvider::install();
        let dir = TestDir::new();
        let consul = FakeConsul::start().await;
        let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
        let certs = CertStore::empty();
        certs
            .install_pem(
                ck.cert.pem().as_bytes(),
                ck.signing_key.serialize_pem().as_bytes(),
            )
            .unwrap();
        let snapshot: SharedSnapshot = Arc::new(ArcSwap::from_pointee(Snapshot {
            overrides: Default::default(),
            zones: Default::default(),
            shared: SharedConfig::parse("").unwrap(),
        }));
        let client = Client::new(consul.url(), None);
        let writer = Writer::new(client.clone(), PREFIX.into());
        let tokens = TokenStore::new_shared(dir.0.join("tokens.json"));
        let sync = Arc::new(Syncer::spawn_with(
            client.clone(),
            PREFIX.into(),
            "node-a.example.test".into(),
            LocalCopy::new(dir.0.join("local")),
            snapshot.clone(),
            Arc::new(|_| {}),
            Arc::new(|_: &[u8], _: &[u8]| {}),
            tokens.clone(),
            SyncOptions {
                node_status_every: Duration::from_millis(200),
                max_wait: Duration::from_secs(2),
                backoff_start: Duration::from_millis(50),
                backoff_max: Duration::from_millis(200),
            },
        ));
        let metrics = wayfinder::metrics::MetricsRegistry::new_shared();
        let state = ApiState::new_shared(
            Arc::new(writer.clone()),
            snapshot.clone(),
            sync.clone(),
            tokens.clone(),
            limiter,
            metrics.clone(),
        );
        let server = HttpServer::spawn(
            (Ipv4Addr::LOCALHOST, 0).into(),
            ApiApp::router(state),
            certs,
        )
        .await
        .unwrap();
        let addr: SocketAddr = server.local_addr();
        let http = reqwest::Client::builder()
            .tls_certs_only([reqwest::Certificate::from_der(ck.cert.der()).unwrap()])
            .resolve("localhost", addr)
            .build()
            .unwrap();
        ApiHarness {
            _dir: dir,
            _server: server,
            port: addr.port(),
            http,
            consul,
            writer,
            snapshot,
            client,
            tokens,
            _sync: sync,
            metrics,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("https://localhost:{}/api/v1{path}", self.port)
    }

    /// Mints a token with `scopes` and loads it into this node at once.
    pub async fn token(&self, scopes: &[&str]) -> String {
        let set = ScopeSet::new(scopes.iter().map(|s| Scope::parse(s).unwrap()).collect());
        let minted = TokenWriter::new(self.client.clone(), PREFIX.into())
            .mint("test", &set)
            .await
            .unwrap();
        let list = self.client.list(PREFIX, None).await.unwrap();
        self.tokens.apply(&list, PREFIX);
        minted.token
    }

    pub fn get(&self, path: &str, token: Option<&str>) -> reqwest::RequestBuilder {
        Self::auth(self.http.get(self.url(path)), token)
    }

    pub fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        token: Option<&str>,
        body: Value,
    ) -> reqwest::RequestBuilder {
        Self::auth(self.http.request(method, self.url(path)), token).json(&body)
    }

    /// Puts the zone text in KV as `example.test` and waits until this node serves it.
    pub async fn seed_zone(&self, text: &str) -> u64 {
        let origin = hickory_proto::rr::Name::from_ascii("example.test.").unwrap();
        let z = wayfinder::zone::Zone::parse("example.test.", text).unwrap();
        let out = self.writer.create_zone(&origin, z).await.unwrap();
        let wayfinder::store::SaveOutcome::Saved { index } = out else {
            panic!("seed failed: {out:?}")
        };
        let t = std::time::Instant::now();
        while !self.snapshot.load().zones.contains_key(&origin) {
            assert!(t.elapsed() < Duration::from_secs(10), "zone never synced");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        index
    }

    fn auth(b: reqwest::RequestBuilder, token: Option<&str>) -> reqwest::RequestBuilder {
        match token {
            Some(t) => b.header(AUTHORIZATION, format!("Bearer {t}")),
            None => b,
        }
    }

    /// Status and JSON body of a request.
    pub async fn call(b: reqwest::RequestBuilder) -> (u16, Value) {
        let resp = b.send().await.unwrap();
        let status = resp.status().as_u16();
        let body = resp.json().await.unwrap_or(Value::Null);
        (status, body)
    }

    /// The first error code of a failed envelope.
    pub fn code(body: &Value) -> u64 {
        assert_eq!(body["success"], Value::Bool(false), "{body}");
        body["errors"][0]["code"].as_u64().unwrap()
    }
}
