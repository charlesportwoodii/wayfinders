//! Status page: this node, the peer, Consul and the upstreams. Read only.

use std::time::{SystemTime, UNIX_EPOCH};

use askama::Template;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;

use super::auth::Authed;
use super::common::render;
use super::{Shared, Shell};
use crate::config::node::ListenerKind;
use crate::config::shared::SharedConfig;

/// A node that has not written its status for this long is shown as quiet. The nodes write
/// every 30 seconds.
const QUIET_AFTER_MS: u64 = 120_000;

pub fn routes() -> Router<Shared> {
    Router::new().route("/status", get(show))
}

struct NodeCard {
    name: String,
    pill: &'static str,
    state: &'static str,
    sub: String,
    k1: &'static str,
    v1: String,
    k2: &'static str,
    v2: String,
}

struct ListenerRow {
    name: &'static str,
    addr: String,
}

struct UpRow {
    dot: &'static str,
    addr: String,
    group: String,
}

#[derive(Template)]
#[template(path = "status.html")]
struct StatusPage {
    title: &'static str,
    shell: Shell,
    nodes: Vec<NodeCard>,
    peers_note: String,
    listeners: Vec<ListenerRow>,
    ups: Vec<UpRow>,
}

/// What a node writes under `nodes/<name>`.
#[derive(Deserialize)]
struct NodeStatus {
    applied_index: u64,
    at: u64,
    #[serde(default)]
    version: String,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn ago(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s} s ago"),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    }
}

fn listener_name(kind: ListenerKind) -> &'static str {
    match kind {
        ListenerKind::Udp => "DNS over UDP",
        ListenerKind::Tcp => "DNS over TCP",
        ListenerKind::Dot => "DNS over TLS",
        ListenerKind::Doq => "DNS over QUIC",
        ListenerKind::DohH3 => "DNS over HTTPS (HTTP/3)",
        ListenerKind::Https => "DNS over HTTPS and web UI",
    }
}

/// `default`, or the forward zone the upstream belongs to.
fn group_of(shared: &SharedConfig, addr: std::net::SocketAddr) -> String {
    shared
        .forwards
        .iter()
        .find(|z| z.upstreams.iter().any(|u| u.addr == addr))
        .map(|z| z.name.to_ascii().trim_end_matches('.').to_string())
        .unwrap_or_else(|| "default".into())
}

async fn show(State(st): State<Shared>, authed: Authed) -> Response {
    let status = st.sync.status();
    let now = now_ms();
    let holding = !status.problems.is_empty();
    let mut nodes = vec![NodeCard {
        name: format!("{} (this node)", st.node_name),
        pill: match (status.consul_ok, holding) {
            (_, true) => "pill bad",
            (true, false) => "pill ok",
            (false, false) => "pill warn",
        },
        state: match (status.consul_ok, holding) {
            (_, true) => "Needs attention",
            (true, false) => "In sync",
            (false, false) => "Consul unreachable",
        },
        sub: format!("Version {}", env!("CARGO_PKG_VERSION")),
        k1: "Applied index",
        v1: status.index.to_string(),
        k2: "Last sync",
        v2: status
            .last_sync
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or("Not yet".into(), |d| {
                ago(now.saturating_sub(u64::try_from(d.as_millis()).unwrap_or(0)))
            }),
    }];

    let mut peers_note = String::new();
    match st.writer.list("nodes/").await {
        Ok(list) => {
            let mut peers: Vec<(String, NodeStatus)> = list
                .into_iter()
                .filter_map(|(key, value)| {
                    let name = key.strip_prefix("nodes/")?.to_string();
                    let s = serde_json::from_slice::<NodeStatus>(&value).ok()?;
                    Some((name, s))
                })
                .filter(|(name, _)| *name != st.node_name)
                .collect();
            peers.sort_by(|a, b| a.0.cmp(&b.0));
            if peers.is_empty() {
                peers_note = "The other node has not reported yet.".into();
            }
            nodes.extend(peers.into_iter().map(|(name, s)| {
                let age = now.saturating_sub(s.at);
                let quiet = age > QUIET_AFTER_MS;
                NodeCard {
                    name,
                    pill: if quiet { "pill warn" } else { "pill ok" },
                    state: if quiet { "Quiet" } else { "Reporting" },
                    sub: format!("Version {}", s.version),
                    k1: "Applied index",
                    v1: s.applied_index.to_string(),
                    k2: "Last seen",
                    v2: ago(age),
                }
            }));
        }
        Err(_) => peers_note = "The other node can't be shown while Consul is unreachable.".into(),
    }
    nodes.push(NodeCard {
        name: "Consul".into(),
        pill: if status.consul_ok {
            "pill ok"
        } else {
            "pill bad"
        },
        state: if status.consul_ok {
            "Reachable"
        } else {
            "Unreachable"
        },
        sub: "Shared store for both nodes".into(),
        k1: "Change feed",
        v1: if status.consul_ok {
            "Connected"
        } else {
            "Waiting"
        }
        .into(),
        k2: "Held changes",
        v2: status.problems.len().to_string(),
    });

    let shared = st.snapshot.load().shared.clone();
    let ups = st
        .pools
        .health()
        .into_iter()
        .map(|(u, ok)| UpRow {
            dot: if ok { "dot" } else { "dot bad" },
            group: group_of(&shared, u.addr),
            addr: u.addr.to_string(),
        })
        .collect();

    render(
        StatusCode::OK,
        StatusPage {
            title: "status",
            shell: Shell::new(&st, &authed, "status"),
            nodes,
            peers_note,
            listeners: st
                .listeners
                .iter()
                .map(|(kind, addr)| ListenerRow {
                    name: listener_name(*kind),
                    addr: addr.to_string(),
                })
                .collect(),
            ups,
        },
    )
}
