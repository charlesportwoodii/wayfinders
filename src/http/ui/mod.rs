//! The web UI: shell, login, assets. It shares the HTTPS port with DoH.

pub mod auth;
mod common;
mod forwards;
mod history;
pub mod names;
mod overrides;
mod status;
mod zones;

use std::net::SocketAddr;
use std::sync::Arc;

use askama::Template;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, HeaderValue, REFERRER_POLICY,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;

use crate::config::node::ListenerKind;
use crate::dns::{SharedSnapshot, UpstreamPools};
use crate::store::SyncHandle;
use crate::store::write::Writer;
use auth::{Auth, Authed};

pub struct AppState {
    pub writer: Arc<Writer>,
    pub snapshot: SharedSnapshot,
    pub sync: Arc<SyncHandle>,
    pub pools: Arc<UpstreamPools>,
    pub auth: Arc<Auth>,
    pub node_name: String,
    /// The listeners this node runs, with their bound addresses, for the Status page.
    pub listeners: Vec<(ListenerKind, SocketAddr)>,
}

/// What the handlers share. The state sits behind an `Arc`.
pub type Shared = Arc<AppState>;

const CSP: &str = "default-src 'self'; style-src 'self'; script-src 'self'; img-src 'self' data:; frame-ancestors 'none'";
const ASSET_CACHE: &str = "public, max-age=31536000, immutable";

/// The values `base.html` needs on every page.
pub struct Shell {
    pub version: &'static str,
    pub node_name: String,
    pub csrf: String,
    /// Nav entry to mark: `zones`, `overrides`, `forwarding`, `history` or `status`.
    pub active: &'static str,
    pub dot: &'static str,
    pub state: &'static str,
    /// What the syncer holds back. Every page lists these above its content.
    pub problems: Vec<ShellProblem>,
}

pub struct ShellProblem {
    pub key: String,
    pub detail: String,
}

impl Shell {
    /// The shell of a logged-in page.
    pub fn new(st: &AppState, authed: &Authed, active: &'static str) -> Shell {
        let status = st.sync.status();
        let up = status.consul_ok;
        Shell {
            problems: status
                .problems
                .into_iter()
                .map(|p| ShellProblem {
                    key: p.key,
                    detail: p.detail,
                })
                .collect(),
            csrf: authed.csrf.clone(),
            active,
            dot: if up { "dot" } else { "dot warn" },
            state: if up {
                "Consul reachable"
            } else {
                "Consul unreachable"
            },
            ..Shell::anon(st)
        }
    }

    /// For pages before login: no token, no nav state.
    pub fn anon(st: &AppState) -> Shell {
        Shell {
            version: env!("CARGO_PKG_VERSION"),
            node_name: st.node_name.clone(),
            csrf: String::new(),
            active: "",
            dot: "dot",
            state: "",
            problems: Vec::new(),
        }
    }
}

#[derive(Template)]
#[template(path = "home.html")]
struct HomePage {
    title: &'static str,
    shell: Shell,
}

async fn home(State(st): State<Shared>, authed: Authed) -> Response {
    let page = HomePage {
        title: "home",
        shell: Shell::new(&st, &authed, ""),
    };
    match page.render() {
        Ok(html) => Html(html).into_response(),
        Err(e) => {
            tracing::error!("home page: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

struct Asset {
    path: &'static str,
    content_type: &'static str,
    bytes: &'static [u8],
}

macro_rules! asset {
    ($path:literal, $ct:literal, $file:literal) => {
        Asset {
            path: $path,
            content_type: $ct,
            bytes: include_bytes!(concat!("../../../assets/", $file)),
        }
    };
}

static ASSETS: &[Asset] = &[
    asset!("/assets/style.css", "text/css; charset=utf-8", "style.css"),
    asset!(
        "/assets/htmx.min.js",
        "text/javascript; charset=utf-8",
        "htmx.min.js"
    ),
    asset!(
        "/assets/fonts/Inter-Regular.woff2",
        "font/woff2",
        "fonts/Inter-Regular.woff2"
    ),
    asset!(
        "/assets/fonts/Inter-Medium.woff2",
        "font/woff2",
        "fonts/Inter-Medium.woff2"
    ),
    asset!(
        "/assets/fonts/Inter-SemiBold.woff2",
        "font/woff2",
        "fonts/Inter-SemiBold.woff2"
    ),
    asset!(
        "/assets/fonts/Inter-Bold.woff2",
        "font/woff2",
        "fonts/Inter-Bold.woff2"
    ),
    asset!(
        "/assets/fonts/JetBrainsMono-Regular.woff2",
        "font/woff2",
        "fonts/JetBrainsMono-Regular.woff2"
    ),
    asset!(
        "/assets/fonts/JetBrainsMono-Medium.woff2",
        "font/woff2",
        "fonts/JetBrainsMono-Medium.woff2"
    ),
];

fn asset_routes() -> Router<Shared> {
    ASSETS.iter().fold(Router::new(), |router, a| {
        router.route(
            a.path,
            get(move || async move {
                (
                    [(CONTENT_TYPE, a.content_type), (CACHE_CONTROL, ASSET_CACHE)],
                    a.bytes,
                )
            }),
        )
    })
}

/// Headers for every UI response (not for DoH, which is merged in outside this layer).
async fn ui_headers(req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    if !h.contains_key(CACHE_CONTROL) {
        h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    resp
}

/// The UI routes. Merge this with the DoH router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(home))
        .merge(auth::routes())
        .merge(zones::routes())
        .merge(overrides::routes())
        .merge(forwards::routes())
        .merge(history::routes())
        .merge(status::routes())
        .merge(asset_routes())
        .layer(middleware::from_fn(ui_headers))
        .with_state(Arc::new(state))
}
