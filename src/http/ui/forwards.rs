//! Forwarding page: forward zones, default upstreams and the cache. All of it is the one
//! `shared.hcl` key, so every save is checked by the writer and carries its ModifyIndex.

use std::net::SocketAddr;

use askama::Template;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use hickory_proto::rr::Name;
use serde::Deserialize;

use super::auth::{Authed, CsrfForm};
use super::common::{Banner, issue_text, render, write_failure};
use super::{AppState, Shared, Shell};
use crate::config::shared::{ForwardZone, Protocol, SharedConfig, Upstream};
use crate::store::write::SaveOutcome;

pub fn routes() -> Router<Shared> {
    Router::new().route("/forwards", get(show).post(save))
}

const DEFAULT: &str = "default";

struct UpView {
    order: usize,
    addr: String,
    proto: &'static str,
    proto_cls: &'static str,
    tls: String,
    dot: &'static str,
    state: &'static str,
}

struct Group {
    /// `default`, or the zone name: what the forms post back.
    id: String,
    title: String,
    kind: String,
    removable: bool,
    ups: Vec<UpView>,
}

#[derive(Clone, Default)]
struct FormView {
    name: String,
    address: String,
    protocol: String,
    tls_name: String,
}

#[derive(Template)]
#[template(path = "forwards.html")]
struct ForwardsPage {
    title: &'static str,
    shell: Shell,
    index: u64,
    groups: Vec<Group>,
    max_ttl: u32,
    size: usize,
    banner: Option<Banner>,
    form: FormView,
}

struct Loaded {
    shared: SharedConfig,
    index: u64,
    unreadable: Option<String>,
}

async fn load(st: &AppState) -> Result<Loaded, Box<(StatusCode, Banner)>> {
    match st.writer.read("shared.hcl").await {
        // Nothing saved yet: start from what this node is serving.
        Ok(None) => Ok(Loaded {
            shared: st.snapshot.load().shared.clone(),
            index: 0,
            unreadable: None,
        }),
        Ok(Some((bytes, index))) => {
            let parsed = std::str::from_utf8(&bytes)
                .map_err(|e| e.to_string())
                .and_then(|t| SharedConfig::parse(t).map_err(|e| e.to_string()));
            Ok(match parsed {
                Ok(shared) => Loaded {
                    shared,
                    index,
                    unreadable: None,
                },
                Err(e) => Loaded {
                    shared: st.snapshot.load().shared.clone(),
                    index,
                    unreadable: Some(e),
                },
            })
        }
        Err(e) => Err(Box::new(write_failure(&e))),
    }
}

fn zone_label(z: &ForwardZone) -> String {
    z.name.to_ascii().trim_end_matches('.').to_string()
}

fn page(
    st: &AppState,
    authed: &Authed,
    status: StatusCode,
    l: &Loaded,
    banner: Option<Banner>,
    form: FormView,
) -> Response {
    let health = st.pools.health();
    let ups = |list: &[Upstream]| -> Vec<UpView> {
        list.iter()
            .enumerate()
            .map(|(i, u)| {
                let (dot, state) = match health.iter().find(|(h, _)| h == u) {
                    Some((_, true)) => ("dot", "Healthy"),
                    Some((_, false)) => ("dot bad", "Not answering"),
                    None => ("dot warn", "Not checked yet"),
                };
                let tls = u.protocol == Protocol::Tls;
                UpView {
                    order: i + 1,
                    addr: u.addr.to_string(),
                    proto: if tls {
                        "DoT"
                    } else if u.protocol == Protocol::Tcp {
                        "TCP"
                    } else {
                        "UDP"
                    },
                    proto_cls: if tls { "badge t-A" } else { "badge" },
                    tls: if tls {
                        u.tls_name.clone().unwrap_or_default()
                    } else {
                        "No TLS".into()
                    },
                    dot,
                    state,
                }
            })
            .collect()
    };
    let mut groups: Vec<Group> = l
        .shared
        .forwards
        .iter()
        .map(|z| Group {
            id: zone_label(z),
            title: zone_label(z),
            kind: format!("Forward zone for *.{}", zone_label(z)),
            removable: true,
            ups: ups(&z.upstreams),
        })
        .collect();
    groups.push(Group {
        id: DEFAULT.into(),
        title: "Everything else".into(),
        kind: "Default upstream".into(),
        removable: false,
        ups: ups(&l.shared.default_upstreams),
    });
    let banner = banner.or_else(|| {
        l.unreadable.as_ref().map(|e| {
            Banner::bad(
                "The stored forwarding settings can't be read.",
                format!("{e}. Saving replaces them; the old text stays in History."),
            )
        })
    });
    render(
        status,
        ForwardsPage {
            title: "forwarding",
            shell: Shell::new(st, authed, "forwards"),
            index: l.index,
            groups,
            max_ttl: l.shared.cache.max_ttl,
            size: l.shared.cache.size,
            banner,
            form,
        },
    )
}

fn failed(st: &AppState, authed: &Authed, f: (StatusCode, Banner)) -> Response {
    let l = Loaded {
        shared: st.snapshot.load().shared.clone(),
        index: 0,
        unreadable: None,
    };
    page(st, authed, f.0, &l, Some(f.1), FormView::default())
}

async fn show(State(st): State<Shared>, authed: Authed) -> Response {
    match load(&st).await {
        Ok(l) => page(&st, &authed, StatusCode::OK, &l, None, FormView::default()),
        Err(f) => failed(&st, &authed, *f),
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Form {
    action: String,
    index: u64,
    group: String,
    row: usize,
    name: String,
    address: String,
    protocol: String,
    tls_name: String,
    max_ttl: String,
    size: String,
}

fn upstream_from(f: &Form) -> Result<Upstream, String> {
    let addr = f.address.trim();
    let addr = addr
        .parse::<SocketAddr>()
        .map_err(|_| format!("`{addr}` is not an address with a port, like 192.0.2.53:853"))?;
    let protocol = match f.protocol.trim() {
        "" | "udp" => Protocol::Udp,
        "tcp" => Protocol::Tcp,
        "tls" => Protocol::Tls,
        other => return Err(format!("`{other}` is not udp, tcp or tls")),
    };
    let tls_name = Some(f.tls_name.trim())
        .filter(|n| !n.is_empty() && protocol == Protocol::Tls)
        .map(str::to_string);
    Ok(Upstream {
        addr,
        protocol,
        tls_name,
    })
}

fn group_mut<'a>(s: &'a mut SharedConfig, id: &str) -> Option<&'a mut Vec<Upstream>> {
    if id == DEFAULT {
        return Some(&mut s.default_upstreams);
    }
    s.forwards
        .iter_mut()
        .find(|z| zone_label(z) == id)
        .map(|z| &mut z.upstreams)
}

/// Apply the posted change to `s`. The error is a message for the person.
fn apply(s: &mut SharedConfig, f: &Form) -> Result<(), String> {
    match f.action.as_str() {
        "add_zone" => {
            let label = f.name.trim().trim_end_matches('.').to_ascii_lowercase();
            if label.is_empty() || label == DEFAULT {
                return Err(format!("`{}` is not a zone name to forward", f.name.trim()));
            }
            let name = Name::from_ascii(&label)
                .map_err(|_| format!("`{label}` is not a valid zone name"))?;
            if s.forwards.iter().any(|z| zone_label(z) == label) {
                return Err(format!("{label} is already forwarded"));
            }
            s.forwards.push(ForwardZone {
                name,
                upstreams: vec![upstream_from(f)?],
            });
        }
        "add_upstream" => {
            let u = upstream_from(f)?;
            group_mut(s, &f.group)
                .ok_or_else(|| "That group no longer exists.".to_string())?
                .push(u);
        }
        "remove_upstream" => {
            let list =
                group_mut(s, &f.group).ok_or_else(|| "That group no longer exists.".to_string())?;
            if f.row >= list.len() {
                return Err("That upstream no longer exists.".into());
            }
            list.remove(f.row);
        }
        "remove_zone" => {
            let before = s.forwards.len();
            s.forwards.retain(|z| zone_label(z) != f.group);
            if s.forwards.len() == before {
                return Err("That forward zone no longer exists.".into());
            }
        }
        "cache" => {
            s.cache.max_ttl = f
                .max_ttl
                .trim()
                .parse()
                .map_err(|_| "Longest TTL must be a whole number of seconds".to_string())?;
            s.cache.size = f
                .size
                .trim()
                .parse()
                .map_err(|_| "Entries must be a whole number".to_string())?;
        }
        other => return Err(format!("`{other}` is not something this page does")),
    }
    Ok(())
}

async fn save(State(st): State<Shared>, authed: Authed, CsrfForm(f): CsrfForm<Form>) -> Response {
    let l = match load(&st).await {
        Ok(l) => l,
        Err(e) => return failed(&st, &authed, *e),
    };
    if f.index != l.index {
        return conflict(&st, &authed).await;
    }
    let form = FormView {
        name: f.name.clone(),
        address: f.address.clone(),
        protocol: f.protocol.clone(),
        tls_name: f.tls_name.clone(),
    };
    let refuse = |msg: String| {
        page(
            &st,
            &authed,
            StatusCode::UNPROCESSABLE_ENTITY,
            &l,
            Some(Banner::bad("Not saved.", msg)),
            form.clone(),
        )
    };
    let mut next = l.shared.clone();
    if let Err(m) = apply(&mut next, &f) {
        return refuse(m);
    }
    match st.writer.save_shared(&next, l.index).await {
        Ok(SaveOutcome::Saved { .. }) => Redirect::to("/forwards").into_response(),
        Ok(SaveOutcome::Conflict { .. }) => conflict(&st, &authed).await,
        Ok(SaveOutcome::Invalid(issues)) => refuse(issue_text(&issues)),
        Ok(SaveOutcome::NeedsBulkConfirm { .. }) => page(
            &st,
            &authed,
            StatusCode::INTERNAL_SERVER_ERROR,
            &l,
            Some(Banner::bad(
                "Not saved.",
                "Unexpected answer from the writer.",
            )),
            form,
        ),
        Err(e) => {
            let (status, banner) = write_failure(&e);
            page(&st, &authed, status, &l, Some(banner), form)
        }
    }
}

/// The current settings, read again, with the conflict banner.
async fn conflict(st: &AppState, authed: &Authed) -> Response {
    match load(st).await {
        Ok(l) => page(
            st,
            authed,
            StatusCode::CONFLICT,
            &l,
            Some(Banner::conflict("page", "/forwards".into(), "Reload")),
            FormView::default(),
        ),
        Err(f) => failed(st, authed, *f),
    }
}
