use axum::extract::State;
use axum::response::Response;

use super::ForwardsPageService;
use super::forms::SaveForm;
use crate::http::ui::{Authed, CsrfForm, Shared};

pub(super) async fn show(State(st): State<Shared>, authed: Authed) -> Response {
    ForwardsPageService::new(st).show(&authed).await
}

pub(super) async fn save(
    State(st): State<Shared>,
    authed: Authed,
    CsrfForm(f): CsrfForm<SaveForm>,
) -> Response {
    ForwardsPageService::new(st).save(&authed, f).await
}
