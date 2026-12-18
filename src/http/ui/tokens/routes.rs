use axum::extract::State;
use axum::response::Response;

use super::TokensPageService;
use super::forms::TokenForm;
use crate::http::ui::{Authed, CsrfForm, Shared};

pub(super) async fn show(State(st): State<Shared>, authed: Authed) -> Response {
    TokensPageService::new(st).show(&authed).await
}

pub(super) async fn act(
    State(st): State<Shared>,
    authed: Authed,
    CsrfForm(f): CsrfForm<TokenForm>,
) -> Response {
    TokensPageService::new(st).act(&authed, f).await
}
