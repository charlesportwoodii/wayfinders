mod routes;
mod view;

use axum::Router;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;

use super::{AppState, Authed, PageRenderer, Shared, Shell};
use view::HomeView;

pub struct HomePage;

impl HomePage {
    pub fn routes() -> Router<Shared> {
        Router::new().route("/", get(routes::home))
    }

    fn page(st: &AppState, authed: &Authed) -> Response {
        PageRenderer::render(
            StatusCode::OK,
            HomeView {
                title: "home",
                shell: Shell::new(st, authed, ""),
            },
        )
    }
}
