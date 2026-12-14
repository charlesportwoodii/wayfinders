use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::response::Redirect;

use super::Cookies;
use crate::http::ui::Shared;

/// A request with a valid session. Without one the request is redirected to `/login`.
#[derive(Debug, Clone)]
pub struct Authed {
    pub session_id: String,
    pub csrf: String,
}

impl FromRequestParts<Shared> for Authed {
    type Rejection = Redirect;

    async fn from_request_parts(parts: &mut Parts, state: &Shared) -> Result<Self, Redirect> {
        Cookies::value(&parts.headers, Cookies::SESSION)
            .and_then(|id| state.auth.session(&id))
            .map(|s| Authed {
                session_id: s.id,
                csrf: s.csrf,
            })
            .ok_or_else(|| Redirect::to("/login"))
    }
}
