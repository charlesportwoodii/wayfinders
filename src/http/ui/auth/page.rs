use std::net::SocketAddr;

use askama::Template;
use axum::Router;
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};

use super::login_fields::LoginFields;
use super::view::LoginView;
use super::{Auth, Authed, Cookies, Password, routes};
use crate::http::ui::{AppState, Shared, Shell};

pub struct AuthPage;

impl AuthPage {
    pub fn routes() -> Router<Shared> {
        Router::new()
            .route("/login", get(routes::login_page).post(routes::login_submit))
            .route("/logout", post(routes::logout))
    }

    /// The login form with a fresh pre-session token (in the page and in a cookie).
    fn login_form(st: &AppState, status: StatusCode, error: bool) -> Response {
        let token = match Auth::random_token() {
            Ok(t) => t,
            Err(e) => {
                curia::error!("cannot create a login token", { "error": e.to_string() });
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        };
        let page = LoginView {
            title: "sign in",
            shell: Shell::anon(st),
            csrf: token.clone(),
            error,
        };
        match page.render() {
            Ok(html) => {
                (status, [Cookies::set(&Cookies::login(&token))], Html(html)).into_response()
            }
            Err(e) => {
                curia::error!("login page render failed", { "error": e.to_string() });
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }

    /// The login page, or a redirect home when the request already has a session.
    pub(super) fn show_login(st: &AppState, headers: &HeaderMap) -> Response {
        let signed_in = Cookies::value(headers, Cookies::SESSION)
            .and_then(|id| st.auth.session(&id))
            .is_some();
        if signed_in {
            return Redirect::to("/").into_response();
        }
        Self::login_form(st, StatusCode::OK, false)
    }

    pub(super) async fn submit_login(
        st: &AppState,
        peer: SocketAddr,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Response {
        let ip = peer.ip().to_canonical();
        // Every try counts, including ones that fail the CSRF check.
        if !st.auth.allow_login(ip) {
            curia::warn!("login rate limit hit", { "ip": ip.to_string() });
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [(RETRY_AFTER, "60")],
                "Too many sign-in tries. Wait a minute and try again.",
            )
                .into_response();
        }
        let Ok(fields) = serde_urlencoded::from_bytes::<LoginFields>(body) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let expected = Cookies::value(headers, Cookies::LOGIN).unwrap_or_default();
        if expected.is_empty() || !Password::constant_eq(&fields.csrf, &expected) {
            return (StatusCode::FORBIDDEN, "Missing or wrong CSRF token.").into_response();
        }
        if !st
            .auth
            .check_login(&fields.username, &fields.password)
            .await
        {
            curia::info!("login failed", { "ip": ip.to_string() });
            return Self::login_form(st, StatusCode::UNAUTHORIZED, true);
        }
        // A new id at every login; an id the client already holds is dropped.
        if let Some(old) = Cookies::value(headers, Cookies::SESSION) {
            st.auth.end_session(&old);
        }
        let session = match st.auth.create_session() {
            Ok(s) => s,
            Err(e) => {
                curia::error!("cannot create a session", { "error": e.to_string() });
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        };
        curia::info!("login ok", { "ip": ip.to_string() });
        let mut resp = Redirect::to("/").into_response();
        let h = resp.headers_mut();
        for c in [
            Cookies::session(&session.id),
            Cookies::clear(Cookies::LOGIN, "/login"),
        ] {
            let (k, v) = Cookies::set(&c);
            h.append(k, v);
        }
        resp
    }

    pub(super) fn logout(st: &AppState, authed: &Authed) -> Response {
        st.auth.end_session(&authed.session_id);
        let mut resp = Redirect::to("/login").into_response();
        let (k, v) = Cookies::set(&Cookies::clear(Cookies::SESSION, "/"));
        resp.headers_mut().append(k, v);
        resp
    }
}
