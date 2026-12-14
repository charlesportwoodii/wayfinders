use axum::extract::State;
use axum::response::Response;

use super::HomePage;
use crate::http::ui::{Authed, Shared};

pub(super) async fn home(State(st): State<Shared>, authed: Authed) -> Response {
    HomePage::page(&st, &authed)
}
