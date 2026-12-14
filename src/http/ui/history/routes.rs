use axum::extract::{Path, Query, State};
use axum::response::Response;

use super::HistoryPageService;
use super::forms::{IndexQuery, RestoreForm, ShowQuery};
use crate::http::ui::{Authed, CsrfForm, Shared};

pub(super) async fn index(
    State(st): State<Shared>,
    authed: Authed,
    Query(q): Query<IndexQuery>,
) -> Response {
    HistoryPageService::new(st).index(&authed, q).await
}

pub(super) async fn show(
    State(st): State<Shared>,
    authed: Authed,
    Path(key): Path<String>,
    Query(q): Query<ShowQuery>,
) -> Response {
    HistoryPageService::new(st).show(&authed, &key, q).await
}

pub(super) async fn restore(
    State(st): State<Shared>,
    authed: Authed,
    Path(key): Path<String>,
    CsrfForm(f): CsrfForm<RestoreForm>,
) -> Response {
    HistoryPageService::new(st).restore(&authed, &key, f).await
}
