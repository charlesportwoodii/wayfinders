//! Login, sessions, CSRF and the login rate limit.
//!
//! Sessions live in memory (lost on restart). The session id and its CSRF token are two
//! separate random values. The login form has its own short-lived token: the same value is
//! set as a cookie (`wf_login`, only sent to `/login`) and as a hidden field, and a login
//! only counts when both match (double submit).

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::Duration;

use argon2::password_hash::Error as HashError;
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use askama::Template;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, FromRequest, FromRequestParts, Request, State};
use axum::http::header::{CONTENT_TYPE, COOKIE, RETRY_AFTER, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use subtle::ConstantTimeEq;
use tokio::time::Instant;

use super::{AppState, Shared, Shell};
use crate::config::node::AuthConfig;

pub const SESSION_COOKIE: &str = "wf_session";
pub const LOGIN_COOKIE: &str = "wf_login";

/// A session ends this long after login, however busy it is.
const SESSION_LIFETIME: Duration = Duration::from_secs(12 * 3600);
/// Life of the login form token.
const LOGIN_TOKEN_SECS: u64 = 600;
/// Login tries per client IP in `LOGIN_WINDOW`.
const LOGIN_TRIES: usize = 5;
const LOGIN_WINDOW: Duration = Duration::from_secs(60);
/// When the limiter holds more IPs than this, idle ones are dropped.
const LIMITER_SWEEP_AT: usize = 256;
/// Largest form body read by `CsrfForm`.
const FORM_LIMIT: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("auth password_hash is not a valid argon2 hash: {0}")]
    BadHash(String),
    #[error("password hashing failed: {0}")]
    Hash(String),
    #[error("the system random source failed")]
    Random,
}

/// 32 random bytes from the OS CSPRNG, base64url without padding.
fn random_token() -> Result<String, AuthError> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|_| AuthError::Random)?;
    Ok(URL_SAFE_NO_PAD.encode(b))
}

/// Argon2id hash of `password` as a PHC string, with a random salt.
pub fn hash_password(password: &str) -> Result<String, AuthError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| AuthError::Hash(e.to_string()))
}

/// Constant-time string equality.
pub fn constant_eq(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

struct SessionData {
    csrf: String,
    expires: Instant,
}

#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub id: String,
    pub csrf: String,
}

pub struct Auth {
    username: String,
    hash: String,
    /// Checked when the username is wrong, so both failures take about the same time.
    dummy_hash: String,
    sessions: Mutex<HashMap<String, SessionData>>,
    attempts: Mutex<HashMap<IpAddr, Vec<Instant>>>,
}

impl Auth {
    pub fn new(cfg: &AuthConfig) -> Result<Auth, AuthError> {
        match Argon2::default().verify_password(b"", cfg.password_hash.as_str()) {
            Ok(()) | Err(HashError::PasswordInvalid) => {}
            Err(e) => return Err(AuthError::BadHash(e.to_string())),
        }
        Ok(Auth {
            username: cfg.username.clone(),
            hash: cfg.password_hash.clone(),
            dummy_hash: hash_password(&random_token()?)?,
            sessions: Mutex::new(HashMap::new()),
            attempts: Mutex::new(HashMap::new()),
        })
    }

    /// Check a username and password. The hash work always runs, on a blocking thread.
    pub async fn check_login(&self, username: &str, password: &str) -> bool {
        let user_ok: bool = username.as_bytes().ct_eq(self.username.as_bytes()).into();
        let hash = if user_ok {
            &self.hash
        } else {
            &self.dummy_hash
        }
        .clone();
        let password = password.to_string();
        let verified = tokio::task::spawn_blocking(move || {
            Argon2::default()
                .verify_password(password.as_bytes(), hash.as_str())
                .is_ok()
        })
        .await
        .unwrap_or(false);
        user_ok && verified
    }

    /// Count one login try for `ip`; `false` when it is over the limit.
    pub fn allow_login(&self, ip: IpAddr) -> bool {
        self.allow_login_at(ip, Instant::now())
    }

    fn allow_login_at(&self, ip: IpAddr, now: Instant) -> bool {
        let mut map = self.attempts.lock().unwrap();
        let fresh = |t: &Instant| now.saturating_duration_since(*t) < LOGIN_WINDOW;
        if map.len() > LIMITER_SWEEP_AT {
            map.retain(|_, v| {
                v.retain(fresh);
                !v.is_empty()
            });
        }
        let tries = map.entry(ip).or_default();
        tries.retain(fresh);
        if tries.len() >= LOGIN_TRIES {
            return false;
        }
        tries.push(now);
        true
    }

    /// Start a session with a new id and its own CSRF token.
    pub fn create_session(&self) -> Result<SessionInfo, AuthError> {
        self.create_session_at(Instant::now())
    }

    fn create_session_at(&self, now: Instant) -> Result<SessionInfo, AuthError> {
        let info = SessionInfo {
            id: random_token()?,
            csrf: random_token()?,
        };
        let mut map = self.sessions.lock().unwrap();
        map.retain(|_, s| s.expires > now);
        map.insert(
            info.id.clone(),
            SessionData {
                csrf: info.csrf.clone(),
                expires: now + SESSION_LIFETIME,
            },
        );
        Ok(info)
    }

    pub fn session(&self, id: &str) -> Option<SessionInfo> {
        self.session_at(id, Instant::now())
    }

    fn session_at(&self, id: &str, now: Instant) -> Option<SessionInfo> {
        let mut map = self.sessions.lock().unwrap();
        match map.get(id) {
            Some(s) if s.expires > now => Some(SessionInfo {
                id: id.to_string(),
                csrf: s.csrf.clone(),
            }),
            Some(_) => {
                map.remove(id);
                None
            }
            None => None,
        }
    }

    pub fn end_session(&self, id: &str) {
        self.sessions.lock().unwrap().remove(id);
    }
}

/// The value of cookie `name` in the request headers.
fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

fn set_cookie(value: &str) -> (axum::http::HeaderName, HeaderValue) {
    // Tokens are base64url and the rest is fixed text, so this is always a valid header value.
    (
        SET_COOKIE,
        HeaderValue::from_str(value).unwrap_or_else(|_| HeaderValue::from_static("")),
    )
}

fn session_cookie(id: &str) -> String {
    format!(
        "{SESSION_COOKIE}={id}; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age={}",
        SESSION_LIFETIME.as_secs()
    )
}

fn clear_cookie(name: &str, path: &str) -> String {
    format!("{name}=; HttpOnly; Secure; SameSite=Strict; Path={path}; Max-Age=0")
}

fn login_cookie(token: &str) -> String {
    format!(
        "{LOGIN_COOKIE}={token}; HttpOnly; Secure; SameSite=Strict; Path=/login; Max-Age={LOGIN_TOKEN_SECS}"
    )
}

/// A request with a valid session. Without one the request is redirected to `/login`.
#[derive(Debug, Clone)]
pub struct Authed {
    pub session_id: String,
    pub csrf: String,
}

impl FromRequestParts<Shared> for Authed {
    type Rejection = Redirect;

    async fn from_request_parts(parts: &mut Parts, state: &Shared) -> Result<Self, Redirect> {
        cookie_value(&parts.headers, SESSION_COOKIE)
            .and_then(|id| state.auth.session(&id))
            .map(|s| Authed {
                session_id: s.id,
                csrf: s.csrf,
            })
            .ok_or_else(|| Redirect::to("/login"))
    }
}

/// A form body from a logged-in user that carries the session's `csrf` field.
///
/// A missing or wrong token is 403. `T` must accept (or ignore) the extra `csrf` field, so it
/// must not use `deny_unknown_fields`.
#[derive(Debug)]
pub struct CsrfForm<T>(pub T);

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

impl<T: DeserializeOwned> FromRequest<Shared> for CsrfForm<T> {
    type Rejection = CsrfRejection;

    async fn from_request(req: Request, state: &Shared) -> Result<Self, CsrfRejection> {
        #[derive(Deserialize)]
        struct Token {
            csrf: String,
        }

        let (mut parts, body) = req.into_parts();
        let authed = Authed::from_request_parts(&mut parts, state)
            .await
            .map_err(CsrfRejection::Login)?;
        let is_form = parts
            .headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("application/x-www-form-urlencoded"));
        if !is_form {
            return Err(CsrfRejection::Status(StatusCode::UNSUPPORTED_MEDIA_TYPE));
        }
        let bytes = axum::body::to_bytes(body, FORM_LIMIT)
            .await
            .map_err(|_| CsrfRejection::Status(StatusCode::PAYLOAD_TOO_LARGE))?;
        let token: Token =
            serde_urlencoded::from_bytes(&bytes).map_err(|_| CsrfRejection::Forbidden)?;
        if !constant_eq(&token.csrf, &authed.csrf) {
            return Err(CsrfRejection::Forbidden);
        }
        serde_urlencoded::from_bytes(&bytes)
            .map(CsrfForm)
            .map_err(|_| CsrfRejection::Status(StatusCode::BAD_REQUEST))
    }
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/login", get(login_page).post(login_submit))
        .route("/logout", post(logout))
}

#[derive(Template)]
#[template(path = "login.html")]
struct LoginPage {
    title: &'static str,
    shell: Shell,
    csrf: String,
    error: bool,
}

/// The login form with a fresh pre-session token (in the page and in a cookie).
fn login_form(st: &AppState, status: StatusCode, error: bool) -> Response {
    let token = match random_token() {
        Ok(t) => t,
        Err(e) => {
            tracing::error!("{e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let page = LoginPage {
        title: "sign in",
        shell: Shell::anon(st),
        csrf: token.clone(),
        error,
    };
    match page.render() {
        Ok(html) => (status, [set_cookie(&login_cookie(&token))], Html(html)).into_response(),
        Err(e) => {
            tracing::error!("login page: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn login_page(State(st): State<Shared>, headers: HeaderMap) -> Response {
    let signed_in = cookie_value(&headers, SESSION_COOKIE)
        .and_then(|id| st.auth.session(&id))
        .is_some();
    if signed_in {
        return Redirect::to("/").into_response();
    }
    login_form(&st, StatusCode::OK, false)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LoginFields {
    username: String,
    password: String,
    csrf: String,
}

async fn login_submit(
    State(st): State<Shared>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ip = peer.ip().to_canonical();
    // Every try counts, including ones that fail the CSRF check.
    if !st.auth.allow_login(ip) {
        tracing::warn!(%ip, "login rate limit hit");
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(RETRY_AFTER, "60")],
            "Too many sign-in tries. Wait a minute and try again.",
        )
            .into_response();
    }
    let Ok(fields) = serde_urlencoded::from_bytes::<LoginFields>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let expected = cookie_value(&headers, LOGIN_COOKIE).unwrap_or_default();
    if expected.is_empty() || !constant_eq(&fields.csrf, &expected) {
        return (StatusCode::FORBIDDEN, "Missing or wrong CSRF token.").into_response();
    }
    if !st
        .auth
        .check_login(&fields.username, &fields.password)
        .await
    {
        tracing::info!(%ip, "login failed");
        return login_form(&st, StatusCode::UNAUTHORIZED, true);
    }
    // A new id at every login; an id the client already holds is dropped.
    if let Some(old) = cookie_value(&headers, SESSION_COOKIE) {
        st.auth.end_session(&old);
    }
    let session = match st.auth.create_session() {
        Ok(s) => s,
        Err(e) => {
            tracing::error!("{e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    tracing::info!(%ip, "login ok");
    let mut resp = Redirect::to("/").into_response();
    let h = resp.headers_mut();
    for c in [
        session_cookie(&session.id),
        clear_cookie(LOGIN_COOKIE, "/login"),
    ] {
        let (k, v) = set_cookie(&c);
        h.append(k, v);
    }
    resp
}

#[derive(Deserialize)]
struct NoFields {}

async fn logout(State(st): State<Shared>, authed: Authed, _form: CsrfForm<NoFields>) -> Response {
    st.auth.end_session(&authed.session_id);
    let mut resp = Redirect::to("/login").into_response();
    let (k, v) = set_cookie(&clear_cookie(SESSION_COOKIE, "/"));
    resp.headers_mut().append(k, v);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> Auth {
        Auth::new(&AuthConfig {
            username: "u".into(),
            password_hash: hash_password("p").unwrap(),
        })
        .unwrap()
    }

    #[test]
    fn session_expires_after_twelve_hours() {
        let a = auth();
        let t0 = Instant::now();
        let s = a.create_session_at(t0).unwrap();
        assert_ne!(s.id, s.csrf);
        assert!(
            a.session_at(&s.id, t0 + Duration::from_secs(12 * 3600 - 1))
                .is_some()
        );
        assert!(
            a.session_at(&s.id, t0 + Duration::from_secs(12 * 3600))
                .is_none()
        );
        // Gone for good, not only hidden.
        assert!(a.session_at(&s.id, t0).is_none());
    }

    #[test]
    fn limiter_window_slides_and_stays_small() {
        let a = auth();
        let ip: IpAddr = "192.0.2.1".parse().unwrap();
        let t0 = Instant::now();
        for _ in 0..5 {
            assert!(a.allow_login_at(ip, t0));
        }
        assert!(!a.allow_login_at(ip, t0 + Duration::from_secs(59)));
        assert!(a.allow_login_at(ip, t0 + Duration::from_secs(60)));
        // Many one-time IPs do not pile up once they are idle.
        for i in 0..1000u32 {
            let other = IpAddr::from([10, 0, (i >> 8) as u8, i as u8]);
            a.allow_login_at(other, t0);
        }
        a.allow_login_at(ip, t0 + Duration::from_secs(300));
        assert!(a.attempts.lock().unwrap().len() <= LIMITER_SWEEP_AT + 1);
    }

    #[test]
    fn bad_hash_is_refused_at_startup() {
        let r = Auth::new(&AuthConfig {
            username: "u".into(),
            password_hash: "plaintext".into(),
        });
        assert!(matches!(r, Err(AuthError::BadHash(_))));
    }

    #[test]
    fn cookie_parsing_picks_the_named_cookie() {
        let mut h = HeaderMap::new();
        h.append(COOKIE, HeaderValue::from_static("a=1; wf_session=abc; b=2"));
        assert_eq!(cookie_value(&h, "wf_session").as_deref(), Some("abc"));
        assert_eq!(cookie_value(&h, "wf"), None);
    }

    #[test]
    fn constant_eq_compares_values() {
        assert!(constant_eq("abc", "abc"));
        assert!(!constant_eq("abc", "abd"));
        assert!(!constant_eq("abc", "ab"));
    }
}
