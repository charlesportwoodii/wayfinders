//! In-process RFC 8555 server on https://localhost:<port> with a test CA. It does not check JWS
//! signatures. DNS-01 is checked by computing the expected value from the account key and
//! looking it up through a fake Cloudflare.

mod authz;
mod order;
mod shared;
mod state;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State as AxState};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder;
use hyper_util::service::TowerToHyperService;
use rcgen::{
    BasicConstraints, CertificateParams, CertificateSigningRequestParams, IsCa, Issuer, KeyPair,
};
use rustls::pki_types::{CertificateDer, CertificateSigningRequestDer, PrivateKeyDer};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::{JoinHandle, JoinSet};
use tokio_rustls::TlsAcceptor;
use url::Url;

use super::fake_cloudflare::TxtLookup;
use authz::Authz;
use order::Order;
use shared::Shared;
use state::State;

type App = Arc<Shared>;

pub struct FakeAcme {
    shared: App,
    ca_der: CertificateDer<'static>,
    port: u16,
    task: JoinHandle<()>,
}

impl FakeAcme {
    pub async fn start(txt: TxtLookup) -> FakeAcme {
        wayfinder::tls::RingProvider::install();
        let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca_key = KeyPair::generate().unwrap();
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();
        let ca_der = ca_cert.der().clone();
        let ca_pem = ca_cert.pem();
        let ca = Issuer::new(ca_params, ca_key);

        let server_key = KeyPair::generate().unwrap();
        let server_cert = CertificateParams::new(vec!["localhost".to_string()])
            .unwrap()
            .signed_by(&server_key, &ca)
            .unwrap();
        let tls = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![server_cert.der().clone()],
                PrivateKeyDer::try_from(server_key.serialize_der()).unwrap(),
            )
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(tls));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared: App = Arc::new(Shared {
            state: Mutex::new(State {
                base: format!("https://localhost:{port}"),
                ..State::default()
            }),
            txt,
            ca,
            ca_pem,
        });
        let app = Router::new()
            .route("/directory", get(directory))
            .route("/new-nonce", get(new_nonce))
            .route("/new-account", post(new_account))
            .route("/new-order", post(new_order))
            .route("/authz/{id}", post(authz_get))
            .route("/chall/{id}", post(challenge))
            .route("/order/{id}", post(order_get))
            .route("/order/{id}/finalize", post(finalize))
            .route("/cert/{id}", post(cert))
            .with_state(shared.clone());
        let task = tokio::spawn(async move {
            let mut conns = JoinSet::new();
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    continue;
                };
                let acceptor = acceptor.clone();
                let svc = TowerToHyperService::new(app.clone());
                conns.spawn(async move {
                    let Ok(tls) = acceptor.accept(sock).await else {
                        return;
                    };
                    let _ = Builder::new(TokioExecutor::new())
                        .serve_connection(TokioIo::new(tls), svc)
                        .await;
                });
            }
        });
        FakeAcme {
            shared,
            ca_der,
            port,
            task,
        }
    }

    pub fn directory(&self) -> Url {
        Url::parse(&format!("https://localhost:{}/directory", self.port)).unwrap()
    }

    pub fn ca_der(&self) -> CertificateDer<'static> {
        self.ca_der.clone()
    }

    pub fn new_account_calls(&self) -> usize {
        self.shared.state.lock().unwrap().new_account_calls
    }

    pub fn orders(&self) -> usize {
        self.shared.state.lock().unwrap().orders.len()
    }
}

impl Drop for FakeAcme {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn nonce(s: &App) -> HeaderValue {
    let mut st = s.state.lock().unwrap();
    st.nonce += 1;
    HeaderValue::from_str(&format!("nonce-{}", st.nonce)).unwrap()
}

fn reply(s: &App, status: StatusCode, location: Option<String>, body: Value) -> Response {
    let mut r = (status, axum::Json(body)).into_response();
    r.headers_mut().insert("Replay-Nonce", nonce(s));
    if let Some(l) = location {
        r.headers_mut()
            .insert(header::LOCATION, HeaderValue::from_str(&l).unwrap());
    }
    r
}

/// The protected header and the payload of a flattened JWS body.
fn jws(body: &Bytes) -> (Value, Value) {
    let v: Value = serde_json::from_slice(body).unwrap();
    let part = |k: &str| {
        let raw = URL_SAFE_NO_PAD
            .decode(v[k].as_str().unwrap_or(""))
            .unwrap_or_default();
        serde_json::from_slice(&raw).unwrap_or(Value::Null)
    };
    (part("protected"), part("payload"))
}

/// RFC 7638 thumbprint of an EC JWK.
fn thumbprint(jwk: &Value) -> String {
    let canon = format!(
        r#"{{"crv":"{}","kty":"{}","x":"{}","y":"{}"}}"#,
        jwk["crv"].as_str().unwrap(),
        jwk["kty"].as_str().unwrap(),
        jwk["x"].as_str().unwrap(),
        jwk["y"].as_str().unwrap()
    );
    URL_SAFE_NO_PAD.encode(ring::digest::digest(
        &ring::digest::SHA256,
        canon.as_bytes(),
    ))
}

fn order_json(st: &State, id: usize) -> Value {
    let o = &st.orders[id];
    let mut v = json!({
        "status": o.status,
        "identifiers": o.names.iter().map(|n| json!({"type": "dns", "value": n})).collect::<Vec<_>>(),
        "authorizations": o.authz.iter().map(|a| format!("{}/authz/{a}", st.base)).collect::<Vec<_>>(),
        "finalize": format!("{}/order/{id}/finalize", st.base),
    });
    if o.chain.is_some() {
        v["certificate"] = json!(format!("{}/cert/{id}", st.base));
    }
    v
}

fn authz_json(st: &State, id: usize) -> Value {
    let a = &st.authz[id];
    json!({
        "status": a.status,
        "identifier": {"type": "dns", "value": a.name},
        "challenges": [{
            "type": "dns-01",
            "url": format!("{}/chall/{id}", st.base),
            "token": a.token,
            "status": a.status,
        }],
    })
}

async fn directory(AxState(s): AxState<App>) -> Response {
    let base = s.state.lock().unwrap().base.clone();
    axum::Json(json!({
        "newNonce": format!("{base}/new-nonce"),
        "newAccount": format!("{base}/new-account"),
        "newOrder": format!("{base}/new-order"),
        "revokeCert": format!("{base}/revoke"),
        "keyChange": format!("{base}/key-change"),
    }))
    .into_response()
}

async fn new_nonce(AxState(s): AxState<App>) -> Response {
    let mut r = StatusCode::OK.into_response();
    r.headers_mut().insert("Replay-Nonce", nonce(&s));
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

async fn new_account(AxState(s): AxState<App>, body: Bytes) -> Response {
    let (protected, payload) = jws(&body);
    let kid = {
        let mut st = s.state.lock().unwrap();
        st.new_account_calls += 1;
        let kid = format!("{}/acct/{}", st.base, st.accounts.len() + 1);
        st.accounts.insert(kid.clone(), protected["jwk"].clone());
        kid
    };
    reply(
        &s,
        StatusCode::CREATED,
        Some(kid),
        json!({"status": "valid", "contact": payload["contact"]}),
    )
}

async fn new_order(AxState(s): AxState<App>, body: Bytes) -> Response {
    let (protected, payload) = jws(&body);
    let kid = protected["kid"].as_str().unwrap_or("").to_owned();
    let (id, v, loc) = {
        let mut st = s.state.lock().unwrap();
        let names: Vec<String> = payload["identifiers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["value"].as_str().unwrap().to_owned())
            .collect();
        let mut authz = Vec::new();
        for n in &names {
            let idx = st.authz.len();
            st.authz.push(Authz {
                name: n.clone(),
                token: format!("token-{idx}"),
                kid: kid.clone(),
                status: "pending".into(),
            });
            authz.push(idx);
        }
        let id = st.orders.len();
        st.orders.push(Order {
            names,
            authz,
            status: "pending".into(),
            chain: None,
        });
        (id, order_json(&st, id), format!("{}/order/{id}", st.base))
    };
    let _ = id;
    reply(&s, StatusCode::CREATED, Some(loc), v)
}

async fn authz_get(AxState(s): AxState<App>, Path(id): Path<usize>) -> Response {
    let v = authz_json(&s.state.lock().unwrap(), id);
    reply(&s, StatusCode::OK, None, v)
}

async fn challenge(AxState(s): AxState<App>, Path(id): Path<usize>) -> Response {
    let (name, token, kid) = {
        let st = s.state.lock().unwrap();
        let a = &st.authz[id];
        (a.name.clone(), a.token.clone(), a.kid.clone())
    };
    let thumb = {
        let st = s.state.lock().unwrap();
        thumbprint(&st.accounts[&kid])
    };
    let key_auth = format!("{token}.{thumb}");
    let expected = URL_SAFE_NO_PAD.encode(ring::digest::digest(
        &ring::digest::SHA256,
        key_auth.as_bytes(),
    ));
    let found = (s.txt)(&format!("_acme-challenge.{name}"));
    let ok = found.contains(&expected);
    let v = {
        let mut st = s.state.lock().unwrap();
        st.authz[id].status = if ok { "valid" } else { "invalid" }.into();
        for o in 0..st.orders.len() {
            if !st.orders[o].authz.contains(&id) || st.orders[o].status != "pending" {
                continue;
            }
            let statuses: Vec<String> = st.orders[o]
                .authz
                .iter()
                .map(|a| st.authz[*a].status.clone())
                .collect();
            if statuses.iter().any(|x| x == "invalid") {
                st.orders[o].status = "invalid".into();
            } else if statuses.iter().all(|x| x == "valid") {
                st.orders[o].status = "ready".into();
            }
        }
        let a = &st.authz[id];
        json!({"type": "dns-01", "url": format!("{}/chall/{id}", st.base), "token": a.token, "status": a.status})
    };
    reply(&s, StatusCode::OK, None, v)
}

async fn order_get(AxState(s): AxState<App>, Path(id): Path<usize>) -> Response {
    let v = order_json(&s.state.lock().unwrap(), id);
    reply(&s, StatusCode::OK, None, v)
}

async fn finalize(AxState(s): AxState<App>, Path(id): Path<usize>, body: Bytes) -> Response {
    let (_, payload) = jws(&body);
    let csr = URL_SAFE_NO_PAD
        .decode(payload["csr"].as_str().unwrap_or(""))
        .unwrap();
    let params =
        CertificateSigningRequestParams::from_der(&CertificateSigningRequestDer::from(csr))
            .unwrap();
    let leaf = params.signed_by(&s.ca).unwrap();
    let chain = format!("{}{}", leaf.pem(), s.ca_pem);
    let v = {
        let mut st = s.state.lock().unwrap();
        st.orders[id].status = "valid".into();
        st.orders[id].chain = Some(chain);
        order_json(&st, id)
    };
    reply(&s, StatusCode::OK, None, v)
}

async fn cert(AxState(s): AxState<App>, Path(id): Path<usize>, _h: HeaderMap) -> Response {
    let chain = s.state.lock().unwrap().orders[id].chain.clone().unwrap();
    let mut r = (StatusCode::OK, chain).into_response();
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/pem-certificate-chain"),
    );
    r.headers_mut().insert("Replay-Nonce", nonce(&s));
    r
}
