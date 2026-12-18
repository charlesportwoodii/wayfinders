use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;

use super::ApiState;
use crate::errors::ApiError;
use crate::tokens::ApiToken;

/// A request with a live API token in `Authorization: Bearer <token>`.
#[derive(Debug, Clone)]
pub struct Bearer {
    pub token: ApiToken,
}

impl Bearer {
    /// The token text of an `Authorization` value. The scheme is matched in any case and
    /// extra spaces are ignored.
    pub fn token_of(header: &str) -> Option<&str> {
        let (scheme, rest) = header.trim().split_once(char::is_whitespace)?;
        scheme
            .eq_ignore_ascii_case("bearer")
            .then(|| rest.trim())
            .filter(|t| !t.is_empty())
    }

    fn client_ip(parts: &Parts) -> IpAddr {
        parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip().to_canonical())
            .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
    }
}

impl FromRequestParts<Arc<ApiState>> for Bearer {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<ApiState>,
    ) -> Result<Bearer, ApiError> {
        if let Some(b) = parts.extensions.get::<Bearer>() {
            return Ok(b.clone());
        }
        let ip = Self::client_ip(parts);
        if state.limiter.blocked(ip) {
            return Err(ApiError::TooManyFailures);
        }
        let token = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(Self::token_of)
            .and_then(|t| state.tokens.verify(t));
        let Some(token) = token else {
            state.limiter.fail(ip);
            return Err(ApiError::Unauthenticated);
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        state.tokens.touch(&token.id, now);
        Ok(Bearer { token })
    }
}
