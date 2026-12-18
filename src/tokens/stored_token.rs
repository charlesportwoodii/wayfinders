use serde::{Deserialize, Serialize};

/// The JSON value of `<prefix>tokens/<id>`, and of each entry in the local token file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredToken {
    pub name: String,
    pub hash: String,
    pub scopes: Vec<String>,
    pub created_at: u64,
}
