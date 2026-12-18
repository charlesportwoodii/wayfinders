use super::{Scope, ScopeSet, StoredToken};

/// A live token, as the API checks it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiToken {
    pub id: String,
    pub name: String,
    pub hash: String,
    pub scopes: ScopeSet,
    pub created_at: u64,
}

impl ApiToken {
    /// The token for `id`, or `None` when the hash is not 64 lowercase hex characters or a
    /// scope does not parse.
    pub fn from_stored(id: &str, stored: StoredToken) -> Option<ApiToken> {
        let hash_ok = stored.hash.len() == 64
            && stored
                .hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !hash_ok {
            return None;
        }
        let scopes = stored
            .scopes
            .iter()
            .map(|s| Scope::parse(s))
            .collect::<Option<Vec<_>>>()?;
        Some(ApiToken {
            id: id.to_string(),
            name: stored.name,
            hash: stored.hash,
            scopes: ScopeSet::new(scopes),
            created_at: stored.created_at,
        })
    }

    pub fn to_stored(&self) -> StoredToken {
        StoredToken {
            name: self.name.clone(),
            hash: self.hash.clone(),
            scopes: self.scopes.scopes().iter().map(Scope::to_text).collect(),
            created_at: self.created_at,
        }
    }
}
