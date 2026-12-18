use std::time::{SystemTime, UNIX_EPOCH};

use super::{Minted, Scope, ScopeSet, StoredToken, TokenFormat};
use crate::consul::{Client, TxnOp};
use crate::errors::TokenError;

/// Issues, rotates and revokes API tokens in Consul. Only the hash of a secret is stored.
#[derive(Clone)]
pub struct TokenWriter {
    client: Client,
    prefix: String,
}

impl TokenWriter {
    /// Attempts at an unused id before giving up. A collision over 62^8 ids is not expected.
    const MINT_TRIES: usize = 3;

    pub fn new(client: Client, prefix: String) -> TokenWriter {
        TokenWriter { client, prefix }
    }

    pub async fn mint(&self, name: &str, scopes: &ScopeSet) -> Result<Minted, TokenError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(TokenError::Invalid("a token needs a name".into()));
        }
        if scopes.scopes().is_empty() {
            return Err(TokenError::Invalid(
                "a token needs at least one scope".into(),
            ));
        }
        let scopes: Vec<String> = scopes.scopes().iter().map(Scope::to_text).collect();
        for _ in 0..Self::MINT_TRIES {
            let (id, secret, value) = Self::fresh(name, &scopes)?;
            if self.client.cas_put(&self.key(&id), &value, 0, 0).await? {
                return Ok(Minted {
                    token: TokenFormat::compose(&id, &secret),
                    id,
                });
            }
        }
        Err(TokenError::Conflict)
    }

    /// Deletes a token. Returns false when no token has that id.
    pub async fn revoke(&self, id: &str) -> Result<bool, TokenError> {
        let key = self.key(id);
        if self.client.get(&key).await?.is_none() {
            return Ok(false);
        }
        self.client.delete(&key).await?;
        Ok(true)
    }

    /// Issues a token with the same name and scopes as `id`, and deletes `id`, in one
    /// transaction.
    pub async fn rotate(&self, id: &str) -> Result<Minted, TokenError> {
        let old = self
            .client
            .get(&self.key(id))
            .await?
            .ok_or_else(|| TokenError::UnknownId(id.to_string()))?;
        let current: StoredToken = serde_json::from_slice(&old.value)
            .map_err(|_| TokenError::Invalid(format!("token {id} is not valid")))?;
        let (new_id, secret, value) = Self::fresh(&current.name, &current.scopes)?;
        let ops = [
            TxnOp::DeleteCas {
                key: self.key(id),
                index: old.modify_index,
            },
            TxnOp::Cas {
                key: self.key(&new_id),
                value,
                flags: 0,
                index: 0,
            },
        ];
        if !self.client.txn(&ops).await? {
            return Err(TokenError::Conflict);
        }
        Ok(Minted {
            token: TokenFormat::compose(&new_id, &secret),
            id: new_id,
        })
    }

    /// A new id, secret and the stored JSON for them.
    fn fresh(name: &str, scopes: &[String]) -> Result<(String, String, Vec<u8>), TokenError> {
        let (id, secret) = TokenFormat::mint().ok_or(TokenError::Random)?;
        let stored = StoredToken {
            name: name.to_string(),
            hash: TokenFormat::hash(&secret),
            scopes: scopes.to_vec(),
            created_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
        };
        let value = serde_json::to_vec(&stored).map_err(|e| TokenError::Invalid(e.to_string()))?;
        Ok((id, secret, value))
    }

    fn key(&self, id: &str) -> String {
        format!("{}tokens/{id}", self.prefix)
    }
}
