//! Login, sessions, CSRF and the login rate limit.
//!
//! Sessions live in memory (lost on restart). The session id and its CSRF token are two
//! separate random values. The login form has its own short-lived token: the same value is
//! set as a cookie (`wf_login`, only sent to `/login`) and as a hidden field, and a login
//! only counts when both match (double submit).

mod authed;
mod cookies;
mod csrf_form;
mod csrf_rejection;
mod csrf_token;
mod login_fields;
mod no_fields;
mod page;
mod password;
mod routes;
mod session_data;
mod session_info;
mod view;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Duration;

use argon2::password_hash::Error as HashError;
use argon2::{Argon2, PasswordVerifier};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use subtle::ConstantTimeEq;
use tokio::time::Instant;

use crate::config::AuthConfig;
use crate::errors::AuthError;
use cookies::Cookies;
use no_fields::NoFields;
use session_data::SessionData;

pub use authed::Authed;
pub use csrf_form::CsrfForm;
pub use csrf_rejection::CsrfRejection;
pub use page::AuthPage;
pub use password::Password;
pub use session_info::SessionInfo;

/// A session ends this long after login, however busy it is.
const SESSION_LIFETIME: Duration = Duration::from_secs(12 * 3600);
/// Life of the login form token.
const LOGIN_TOKEN_SECS: u64 = 600;
/// Login tries per client IP in `LOGIN_WINDOW`.
const LOGIN_TRIES: usize = 5;
const LOGIN_WINDOW: Duration = Duration::from_secs(60);
/// When the limiter holds more IPs than this, idle ones are dropped.
const LIMITER_SWEEP_AT: usize = 256;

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
            dummy_hash: Password::hash(&Self::random_token()?)?,
            sessions: Mutex::new(HashMap::new()),
            attempts: Mutex::new(HashMap::new()),
        })
    }

    /// 32 random bytes from the OS CSPRNG, base64url without padding.
    pub(super) fn random_token() -> Result<String, AuthError> {
        let mut b = [0u8; 32];
        getrandom::fill(&mut b).map_err(|_| AuthError::Random)?;
        Ok(URL_SAFE_NO_PAD.encode(b))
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
        let now = Instant::now();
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
        let now = Instant::now();
        let info = SessionInfo {
            id: Self::random_token()?,
            csrf: Self::random_token()?,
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
        let now = Instant::now();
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
