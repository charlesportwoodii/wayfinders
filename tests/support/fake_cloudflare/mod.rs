//! In-process fake of the Cloudflare API (`/client/v4/`) and of its DoH JSON resolver
//! (`/dns-query`), on 127.0.0.1:0.

mod record;
mod state;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{Path, Query, State as AxState};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use url::Url;

use record::Record;
use state::State;

type App = Arc<Mutex<State>>;

/// TXT values for a record name.
pub type TxtLookup = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>;

pub struct FakeCloudflare {
    state: App,
    addr: std::net::SocketAddr,
    task: JoinHandle<()>,
}

impl FakeCloudflare {
    /// `zones` are zone names; each gets an id `zone-<n>`.
    pub async fn start(zones: &[&str]) -> FakeCloudflare {
        let state: App = Arc::new(Mutex::new(State {
            zones: zones
                .iter()
                .enumerate()
                .map(|(i, z)| (format!("zone-{i}"), z.to_string()))
                .collect(),
            visible_after: Some(Duration::ZERO),
            ..State::default()
        }));
        let app = Router::new()
            .route("/client/v4/zones", get(zones_list))
            .route(
                "/client/v4/zones/{zone}/dns_records",
                axum::routing::post(record_create),
            )
            .route(
                "/client/v4/zones/{zone}/dns_records/{id}",
                delete(record_delete),
            )
            .route("/dns-query", get(doh))
            .with_state(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        FakeCloudflare { state, addr, task }
    }

    pub fn api_base(&self) -> Url {
        Url::parse(&format!("http://{}/client/v4/", self.addr)).unwrap()
    }

    pub fn doh_url(&self) -> Url {
        Url::parse(&format!("http://{}/dns-query", self.addr)).unwrap()
    }

    /// New records show in DoH answers after `delay`; `None` means never.
    pub fn set_visible_after(&self, delay: Option<Duration>) {
        self.state.lock().unwrap().visible_after = delay;
    }

    /// Every API call fails with `status` and a Cloudflare error body holding `message`.
    pub fn fail_api(&self, status: u16, message: &str) {
        self.state.lock().unwrap().fail = Some((status, message.to_owned()));
    }

    /// (zone id, name, content) of every record that exists now.
    pub fn records(&self) -> Vec<(String, String, String)> {
        self.state
            .lock()
            .unwrap()
            .records
            .iter()
            .map(|r| (r.zone_id.clone(), r.name.clone(), r.content.clone()))
            .collect()
    }

    /// A lookup of the TXT values that exist now for a name, for a fake ACME server to validate
    /// DNS-01 against.
    pub fn txt_lookup(&self) -> TxtLookup {
        let state = self.state.clone();
        Arc::new(move |name: &str| {
            state
                .lock()
                .unwrap()
                .records
                .iter()
                .filter(|r| r.name.eq_ignore_ascii_case(name))
                .map(|r| r.content.clone())
                .collect()
        })
    }

    /// The bearer token of every API call, in order.
    pub fn tokens(&self) -> Vec<Option<String>> {
        self.state.lock().unwrap().tokens.clone()
    }

    /// Add a record directly, as if made by the API.
    pub fn insert_record(&self, zone_id: &str, name: &str, content: &str) {
        let mut s = self.state.lock().unwrap();
        s.next_id += 1;
        let id = format!("rec-{}", s.next_id);
        s.records.push(Record {
            zone_id: zone_id.to_owned(),
            id,
            name: name.to_owned(),
            content: content.to_owned(),
            created: Instant::now(),
        });
    }
}

impl Drop for FakeCloudflare {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Record the token; the configured failure, if any.
fn api_gate(s: &App, h: &HeaderMap) -> Option<Response> {
    let token = h
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_owned);
    let mut st = s.lock().unwrap();
    st.tokens.push(token);
    st.fail.clone().map(|(status, message)| {
        (
            StatusCode::from_u16(status).unwrap(),
            axum::Json(json!({"success": false, "errors": [{"code": 10000, "message": message}], "result": null})),
        )
            .into_response()
    })
}

async fn zones_list(AxState(s): AxState<App>, h: HeaderMap) -> Response {
    if let Some(r) = api_gate(&s, &h) {
        return r;
    }
    let st = s.lock().unwrap();
    let result: Vec<Value> = st
        .zones
        .iter()
        .map(|(id, name)| json!({"id": id, "name": name}))
        .collect();
    axum::Json(json!({"success": true, "errors": [], "result": result})).into_response()
}

async fn record_create(
    AxState(s): AxState<App>,
    h: HeaderMap,
    Path(zone): Path<String>,
    axum::Json(body): axum::Json<Value>,
) -> Response {
    if let Some(r) = api_gate(&s, &h) {
        return r;
    }
    let mut st = s.lock().unwrap();
    if !st.zones.iter().any(|(id, _)| *id == zone) {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(
                json!({"success": false, "errors": [{"code": 7003, "message": "no such zone"}]}),
            ),
        )
            .into_response();
    }
    st.next_id += 1;
    let id = format!("rec-{}", st.next_id);
    st.records.push(Record {
        zone_id: zone,
        id: id.clone(),
        name: body["name"].as_str().unwrap_or("").to_owned(),
        content: body["content"].as_str().unwrap_or("").to_owned(),
        created: Instant::now(),
    });
    axum::Json(json!({"success": true, "errors": [], "result": {"id": id}})).into_response()
}

async fn record_delete(
    AxState(s): AxState<App>,
    h: HeaderMap,
    Path((zone, id)): Path<(String, String)>,
) -> Response {
    if let Some(r) = api_gate(&s, &h) {
        return r;
    }
    let mut st = s.lock().unwrap();
    st.records.retain(|r| !(r.zone_id == zone && r.id == id));
    axum::Json(json!({"success": true, "errors": [], "result": {"id": id}})).into_response()
}

async fn doh(AxState(s): AxState<App>, Query(q): Query<BTreeMap<String, String>>) -> Response {
    let name = q.get("name").cloned().unwrap_or_default();
    let st = s.lock().unwrap();
    let answers: Vec<Value> = st
        .records
        .iter()
        .filter(|r| r.name.eq_ignore_ascii_case(name.trim_end_matches('.')))
        .filter(|r| st.visible_after.is_some_and(|d| r.created.elapsed() >= d))
        .map(|r| json!({"name": r.name, "type": 16, "TTL": 60, "data": format!("\"{}\"", r.content)}))
        .collect();
    axum::Json(json!({"Status": 0, "Answer": answers})).into_response()
}
