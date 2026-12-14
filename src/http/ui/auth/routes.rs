use std::net::SocketAddr;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use axum::response::Response;

use super::{AuthPage, Authed, CsrfForm, NoFields};
use crate::http::ui::Shared;

pub(super) async fn login_page(State(st): State<Shared>, headers: HeaderMap) -> Response {
    AuthPage::show_login(&st, &headers)
}

pub(super) async fn login_submit(
    State(st): State<Shared>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    AuthPage::submit_login(&st, peer, &headers, &body).await
}

pub(super) async fn logout(
    State(st): State<Shared>,
    authed: Authed,
    _form: CsrfForm<NoFields>,
) -> Response {
    AuthPage::logout(&st, &authed)
}
