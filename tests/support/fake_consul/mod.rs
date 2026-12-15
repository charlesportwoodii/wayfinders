//! In-process fake Consul on 127.0.0.1:0: `/v1/kv`, `/v1/txn` and `/v1/session` with real
//! blocking queries.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder;
use hyper_util::service::TowerToHyperService;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};
use url::Url;

mod entry;
mod inner;
mod session;
mod shared;

use entry::Entry;
use inner::Inner;
use session::Session;
use shared::Shared;

type App = Arc<Shared>;

pub struct FakeConsul {
    pub(crate) shared: App,
    task: Option<JoinHandle<()>>,
}

impl FakeConsul {
    pub async fn start() -> FakeConsul {
        Self::start_with(None).await
    }

    pub(crate) async fn start_with(required_token: Option<String>) -> FakeConsul {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, _) = watch::channel((1, 0));
        let shared: App = Arc::new(Shared {
            inner: Mutex::new(Inner {
                index: 1,
                required_token,
                ..Inner::default()
            }),
            tx,
            addr,
        });
        let app = Router::new()
            .route(
                "/v1/kv/",
                get(kv_get_root).put(kv_put_root).delete(kv_delete_root),
            )
            .route("/v1/kv/{*key}", get(kv_get).put(kv_put).delete(kv_delete))
            .route("/v1/txn", axum::routing::put(txn))
            .route("/v1/session/create", axum::routing::put(session_create))
            .route("/v1/session/renew/{id}", axum::routing::put(session_renew))
            .route(
                "/v1/session/destroy/{id}",
                axum::routing::put(session_destroy),
            )
            .with_state(shared.clone());
        let task = tokio::spawn(async move {
            // Connections live in the set, so stopping (aborting) this task drops them too.
            let mut conns = JoinSet::new();
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    continue;
                };
                let svc = TowerToHyperService::new(app.clone());
                conns.spawn(async move {
                    let _ = Builder::new(TokioExecutor::new())
                        .serve_connection(TokioIo::new(sock), svc)
                        .await;
                });
            }
        });
        FakeConsul {
            shared,
            task: Some(task),
        }
    }

    pub fn url(&self) -> Url {
        Url::parse(&format!("http://{}", self.shared.addr)).unwrap()
    }

    /// Stop serving and drop open connections. The port is not reused.
    pub fn stop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

impl Drop for FakeConsul {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Record the token; `false` when the fake requires a token and this one does not match.
fn note_token(s: &App, h: &HeaderMap) -> bool {
    let t = h
        .get("X-Consul-Token")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let mut inner = s.inner.lock().unwrap();
    let ok = inner.required_token.is_none() || inner.required_token == t;
    inner.tokens.push(t);
    if inner.end_expired() {
        commit(s, &mut inner, |_, _| {});
    }
    ok
}

fn denied() -> Response {
    (StatusCode::FORBIDDEN, "Permission denied").into_response()
}

/// Commit a change: bump the index, stamp it with `apply`, wake waiters.
fn commit(s: &App, inner: &mut Inner, apply: impl FnOnce(&mut Inner, u64)) {
    inner.index += 1;
    let idx = inner.index;
    apply(inner, idx);
    s.tx.send_modify(|v| v.0 = idx);
}

fn parse_wait(q: &BTreeMap<String, String>) -> Duration {
    let w = q.get("wait").map(String::as_str).unwrap_or("5m");
    if let Some(ms) = w.strip_suffix("ms") {
        Duration::from_millis(ms.parse().unwrap_or(0))
    } else if let Some(s) = w.strip_suffix('s') {
        Duration::from_secs(s.parse().unwrap_or(0))
    } else {
        Duration::from_secs(300)
    }
}

async fn list(s: App, h: HeaderMap, prefix: String, q: BTreeMap<String, String>) -> Response {
    if !note_token(&s, &h) {
        return denied();
    }
    if let Some(min) = q.get("index").and_then(|v| v.parse::<u64>().ok()) {
        let deadline = tokio::time::Instant::now() + parse_wait(&q);
        let mut rx = s.tx.subscribe();
        let start_epoch = rx.borrow().1;
        loop {
            let (idx, epoch) = *rx.borrow_and_update();
            if idx > min || epoch != start_epoch {
                break;
            }
            if tokio::time::timeout_at(deadline, rx.changed())
                .await
                .is_err()
            {
                break;
            }
        }
    }
    let inner = s.inner.lock().unwrap();
    let entries: Vec<Value> = inner
        .data
        .iter()
        .filter(|(k, _)| {
            if q.contains_key("recurse") {
                k.starts_with(&prefix)
            } else {
                **k == prefix
            }
        })
        .map(|(k, e)| {
            json!({"Key": k, "Value": (!e.value.is_empty()).then(|| STANDARD.encode(&e.value)), "Flags": e.flags,
                   "ModifyIndex": e.modify_index, "CreateIndex": e.modify_index, "LockIndex": 0,
                   "Session": e.session})
        })
        .collect();
    let mut headers = [("X-Consul-Index", inner.index.to_string())];
    if entries.is_empty() {
        return (StatusCode::NOT_FOUND, headers, "").into_response();
    }
    (
        StatusCode::OK,
        std::mem::take(&mut headers),
        axum::Json(entries),
    )
        .into_response()
}

async fn kv_get(
    State(s): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Query(q): Query<BTreeMap<String, String>>,
) -> Response {
    list(s, h, key, q).await
}

async fn kv_get_root(
    State(s): State<App>,
    h: HeaderMap,
    Query(q): Query<BTreeMap<String, String>>,
) -> Response {
    list(s, h, String::new(), q).await
}

fn put(s: App, h: HeaderMap, key: String, q: BTreeMap<String, String>, body: Bytes) -> Response {
    if !note_token(&s, &h) {
        return denied();
    }
    let flags = q.get("flags").and_then(|v| v.parse().ok()).unwrap_or(0);
    let cas = q.get("cas").and_then(|v| v.parse::<u64>().ok());
    let mut inner = s.inner.lock().unwrap();
    let holder = inner.data.get(&key).and_then(|e| e.session.clone());
    let mut session = holder.clone();
    if let Some(sid) = q.get("acquire") {
        if let Some((k, v)) = inner.before_acquire.take() {
            commit(&s, &mut inner, |i, idx| {
                i.data.insert(
                    k,
                    Entry {
                        value: v,
                        flags: 0,
                        modify_index: idx,
                        session: None,
                    },
                );
            });
        }
        if !inner.sessions.contains_key(sid) {
            return (StatusCode::INTERNAL_SERVER_ERROR, "invalid session").into_response();
        }
        if holder.as_ref().is_some_and(|h| h != sid) {
            return "false".into_response();
        }
        session = Some(sid.clone());
    }
    if let Some(sid) = q.get("release") {
        if holder.as_ref() != Some(sid) {
            return "false".into_response();
        }
        session = None;
    }
    if let Some(cas) = cas {
        let current = inner.data.get(&key).map(|e| e.modify_index);
        let ok = if cas == 0 {
            current.is_none()
        } else {
            current == Some(cas)
        };
        if !ok {
            return "false".into_response();
        }
    }
    commit(&s, &mut inner, |i, idx| {
        i.data.insert(
            key,
            Entry {
                value: body.to_vec(),
                flags,
                modify_index: idx,
                session,
            },
        );
    });
    "true".into_response()
}

async fn kv_put(
    State(s): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Query(q): Query<BTreeMap<String, String>>,
    body: Bytes,
) -> Response {
    put(s, h, key, q, body)
}

async fn kv_put_root(
    State(s): State<App>,
    h: HeaderMap,
    Query(q): Query<BTreeMap<String, String>>,
    body: Bytes,
) -> Response {
    put(s, h, String::new(), q, body)
}

fn delete(s: App, h: HeaderMap, key: String) -> Response {
    if !note_token(&s, &h) {
        return denied();
    }
    let mut inner = s.inner.lock().unwrap();
    if inner.data.contains_key(&key) {
        commit(&s, &mut inner, |i, _| {
            i.data.remove(&key);
        });
    }
    "true".into_response()
}

async fn kv_delete(State(s): State<App>, h: HeaderMap, Path(key): Path<String>) -> Response {
    delete(s, h, key)
}

async fn kv_delete_root(State(s): State<App>, h: HeaderMap) -> Response {
    delete(s, h, String::new())
}

/// Consul rejects transactions with more operations than this.
pub const MAX_TXN_OPS: usize = 64;

async fn txn(State(s): State<App>, h: HeaderMap, body: Bytes) -> Response {
    let allowed = note_token(&s, &h);
    let Ok(ops) = serde_json::from_slice::<Vec<Value>>(&body) else {
        return (StatusCode::BAD_REQUEST, "bad txn body").into_response();
    };
    if ops.len() > MAX_TXN_OPS {
        let msg = format!(
            "Transaction contains too many operations ({} > {MAX_TXN_OPS})",
            ops.len()
        );
        return (StatusCode::PAYLOAD_TOO_LARGE, msg).into_response();
    }
    if !allowed {
        let errors: Vec<Value> = (0..ops.len())
            .map(|n| json!({"OpIndex": n, "What": "Permission denied"}))
            .collect();
        return (
            StatusCode::CONFLICT,
            axum::Json(json!({"Results": null, "Errors": errors})),
        )
            .into_response();
    }
    let mut inner = s.inner.lock().unwrap();
    let next = inner.index + 1;
    let mut work = inner.data.clone();
    let mut errors = Vec::new();
    for (n, op) in ops.iter().enumerate() {
        let kv = &op["KV"];
        let verb = kv["Verb"].as_str().unwrap_or("");
        let key = kv["Key"].as_str().unwrap_or("").to_owned();
        let index = kv["Index"].as_u64().unwrap_or(0);
        let flags = kv["Flags"].as_u64().unwrap_or(0);
        let op_session = kv["Session"].as_str().map(str::to_owned);
        let value = kv["Value"]
            .as_str()
            .map(|v| STANDARD.decode(v).unwrap_or_default())
            .unwrap_or_default();
        let current = work.get(&key).map(|e| e.modify_index);
        let holder = work.get(&key).and_then(|e| e.session.clone());
        if verb == "check-session" {
            if current.is_none() {
                errors.push(json!({"OpIndex": n, "What": format!("failed to check session, key {key:?} doesn't exist")}));
            } else if holder != op_session {
                errors.push(json!({"OpIndex": n, "What": format!(
                    "failed session check for key {key:?}, current session {:?} != {:?}",
                    holder.unwrap_or_default(), op_session.unwrap_or_default())}));
            }
            continue;
        }
        let ok = match verb {
            "set" => true,
            "cas" => {
                if index == 0 {
                    current.is_none()
                } else {
                    current == Some(index)
                }
            }
            "delete" => true,
            "delete-cas" => current.is_some() && current == Some(index),
            _ => false,
        };
        if !ok {
            errors.push(json!({"OpIndex": n, "What": format!("failed to {verb} key {key:?}, index is stale")}));
            continue;
        }
        match verb {
            "set" | "cas" => {
                work.insert(
                    key,
                    Entry {
                        value,
                        flags,
                        modify_index: next,
                        session: holder,
                    },
                );
            }
            _ => {
                work.remove(&key);
            }
        }
    }
    if !errors.is_empty() {
        return (
            StatusCode::CONFLICT,
            axum::Json(json!({"Results": null, "Errors": errors})),
        )
            .into_response();
    }
    commit(&s, &mut inner, |i, _| i.data = work);
    axum::Json(json!({"Results": [], "Errors": null})).into_response()
}

async fn session_create(State(s): State<App>, h: HeaderMap, body: Bytes) -> Response {
    if !note_token(&s, &h) {
        return denied();
    }
    let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let ttl = req["TTL"].as_str().map(str::to_owned).unwrap_or_default();
    let ttl = parse_wait(&BTreeMap::from([("wait".to_owned(), ttl)]));
    let mut inner = s.inner.lock().unwrap();
    inner.session_creates += 1;
    let id = format!("session-{}", inner.session_creates);
    inner.sessions.insert(id.clone(), Session::new(ttl));
    axum::Json(json!({"ID": id})).into_response()
}

async fn session_renew(State(s): State<App>, h: HeaderMap, Path(id): Path<String>) -> Response {
    if !note_token(&s, &h) {
        return denied();
    }
    let mut inner = s.inner.lock().unwrap();
    match inner.sessions.get_mut(&id) {
        Some(sess) => {
            sess.last_renew = std::time::Instant::now();
            axum::Json(json!([{"ID": id}])).into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            format!("Session id '{id}' not found"),
        )
            .into_response(),
    }
}

async fn session_destroy(State(s): State<App>, h: HeaderMap, Path(id): Path<String>) -> Response {
    if !note_token(&s, &h) {
        return denied();
    }
    let mut inner = s.inner.lock().unwrap();
    if inner.end_sessions(|sid, _| sid == id) {
        commit(&s, &mut inner, |_, _| {});
    }
    "true".into_response()
}
