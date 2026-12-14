use askama::Template;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};

pub struct PageRenderer;

impl PageRenderer {
    pub fn render(status: StatusCode, page: impl Template) -> Response {
        match page.render() {
            Ok(html) => (status, Html(html)).into_response(),
            Err(e) => {
                curia::error!("page render failed", { "error": e.to_string() });
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }
}
