use std::time::UNIX_EPOCH;

use axum::http::StatusCode;
use axum::response::Response;

use super::view::{ListenerRow, NodeCard, StatusView, UpRow};
use super::{ClockText, NodeStatus};
use crate::http::ui::{Authed, PageRenderer, Shared, Shell};

pub struct StatusPageService {
    state: Shared,
}

impl StatusPageService {
    /// A node that has not written its status for this long is shown as quiet. The nodes write
    /// every 30 seconds.
    const QUIET_AFTER_MS: u64 = 120_000;

    pub fn new(state: Shared) -> StatusPageService {
        StatusPageService { state }
    }

    pub async fn show(&self, authed: &Authed) -> Response {
        let st = &self.state;
        let status = st.sync.status();
        let now = ClockText::now_ms();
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
                    ClockText::ago(now.saturating_sub(u64::try_from(d.as_millis()).unwrap_or(0)))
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
                    let quiet = age > Self::QUIET_AFTER_MS;
                    NodeCard {
                        name,
                        pill: if quiet { "pill warn" } else { "pill ok" },
                        state: if quiet { "Quiet" } else { "Reporting" },
                        sub: format!("Version {}", s.version),
                        k1: "Applied index",
                        v1: s.applied_index.to_string(),
                        k2: "Last seen",
                        v2: ClockText::ago(age),
                    }
                }));
            }
            Err(_) => {
                peers_note = "The other node can't be shown while Consul is unreachable.".into()
            }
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
            .map(|(u, ok)| UpRow::of(&shared, u.addr, ok))
            .collect();

        PageRenderer::render(
            StatusCode::OK,
            StatusView {
                title: "status",
                shell: Shell::new(st, authed, "status"),
                nodes,
                peers_note,
                listeners: st
                    .listeners
                    .iter()
                    .map(|(kind, addr)| ListenerRow::of(*kind, *addr))
                    .collect(),
                ups,
            },
        )
    }
}
