use serde::Serialize;

use crate::tokens::{ApiToken, Scope};

/// What `GET /user/tokens/verify` tells a caller about its own token.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct TokenView {
    pub id: String,
    pub name: String,
    pub status: &'static str,
    pub scopes: Vec<String>,
}

impl TokenView {
    pub fn of(t: &ApiToken) -> TokenView {
        TokenView {
            id: t.id.clone(),
            name: t.name.clone(),
            status: "active",
            scopes: t.scopes.scopes().iter().map(Scope::to_text).collect(),
        }
    }
}
