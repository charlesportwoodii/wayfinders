use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderName, HeaderValue};

use super::{LOGIN_TOKEN_SECS, SESSION_LIFETIME};

/// Reads the cookies of a request and builds the `Set-Cookie` values of a response.
pub struct Cookies;

impl Cookies {
    pub(super) const SESSION: &'static str = "wf_session";
    pub(super) const LOGIN: &'static str = "wf_login";

    /// The value of cookie `name` in the request headers.
    pub(super) fn value(headers: &HeaderMap, name: &str) -> Option<String> {
        headers
            .get_all(COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.to_string())
    }

    pub(super) fn set(value: &str) -> (HeaderName, HeaderValue) {
        // Tokens are base64url and the rest is fixed text, so this is always a valid header value.
        (
            SET_COOKIE,
            HeaderValue::from_str(value).unwrap_or_else(|_| HeaderValue::from_static("")),
        )
    }

    pub(super) fn session(id: &str) -> String {
        format!(
            "{}={id}; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age={}",
            Self::SESSION,
            SESSION_LIFETIME.as_secs()
        )
    }

    pub(super) fn clear(name: &str, path: &str) -> String {
        format!("{name}=; HttpOnly; Secure; SameSite=Strict; Path={path}; Max-Age=0")
    }

    pub(super) fn login(token: &str) -> String {
        format!(
            "{}={token}; HttpOnly; Secure; SameSite=Strict; Path=/login; Max-Age={LOGIN_TOKEN_SECS}",
            Self::LOGIN
        )
    }
}
