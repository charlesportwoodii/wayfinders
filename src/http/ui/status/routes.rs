use axum::extract::State;
use axum::response::Response;

use super::StatusPageService;
use crate::http::ui::{Authed, Shared};

pub(super) async fn show(State(st): State<Shared>, authed: Authed) -> Response {
    StatusPageService::new(st).show(&authed).await
}
