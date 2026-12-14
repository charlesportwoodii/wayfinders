use axum::extract::{Query, State};
use axum::response::Response;

use super::OverridesPageService;
use super::forms::{SaveForm, ShowQuery};
use crate::http::ui::{Authed, CsrfForm, Shared};

pub(super) async fn show(
    State(st): State<Shared>,
    authed: Authed,
    Query(q): Query<ShowQuery>,
) -> Response {
    OverridesPageService::new(st).show(&authed, q).await
}

pub(super) async fn save(
    State(st): State<Shared>,
    authed: Authed,
    CsrfForm(f): CsrfForm<SaveForm>,
) -> Response {
    OverridesPageService::new(st).save(&authed, f).await
}
