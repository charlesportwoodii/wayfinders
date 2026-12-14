use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};

pub enum CsrfRejection {
    Login(Redirect),
    Forbidden,
    Status(StatusCode),
}

impl IntoResponse for CsrfRejection {
    fn into_response(self) -> Response {
        match self {
            CsrfRejection::Login(r) => r.into_response(),
            CsrfRejection::Forbidden => {
                (StatusCode::FORBIDDEN, "Missing or wrong CSRF token.").into_response()
            }
            CsrfRejection::Status(s) => s.into_response(),
        }
    }
}
