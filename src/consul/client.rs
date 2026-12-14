use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use url::Url;

use super::raw_entry::RawEntry;
use super::txn_failure::TxnFailure;
use super::{KvEntry, KvList, TxnOp};
use crate::errors::ConsulError;

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: Url,
    token: Option<String>,
}

/// Slack added to the HTTP timeout on top of a blocking query's wait time.
const WAIT_SLACK: Duration = Duration::from_secs(10);
const PLAIN_TIMEOUT: Duration = Duration::from_secs(10);

impl Client {
    pub fn new(base: Url, token: Option<String>) -> Client {
        // reqwest is built without a default provider; make sure ring is installed.
        crate::tls::RingProvider::install();
        Client {
            http: reqwest::Client::new(),
            base,
            token,
        }
    }

    fn kv_url(&self, key: &str) -> Result<Url, ConsulError> {
        let mut url = self.base.clone();
        {
            let mut seg = url.path_segments_mut().map_err(|()| ConsulError::Url)?;
            seg.pop_if_empty()
                .extend(["v1", "kv"])
                .extend(key.split('/'));
        }
        Ok(url)
    }

    fn txn_url(&self) -> Result<Url, ConsulError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|()| ConsulError::Url)?
            .pop_if_empty()
            .extend(["v1", "txn"]);
        Ok(url)
    }

    fn with_token(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.token {
            Some(t) => req.header("X-Consul-Token", t),
            None => req,
        }
    }

    /// List all keys under `prefix`. `wait = (index, max_wait)` makes a blocking query.
    pub async fn list(
        &self,
        prefix: &str,
        wait: Option<(u64, Duration)>,
    ) -> Result<KvList, ConsulError> {
        let mut url = self.kv_url(prefix)?;
        url.query_pairs_mut().append_pair("recurse", "");
        let mut timeout = PLAIN_TIMEOUT;
        if let Some((index, max)) = wait {
            url.query_pairs_mut()
                .append_pair("index", &index.to_string())
                .append_pair("wait", &format!("{}ms", max.as_millis()));
            timeout = max + WAIT_SLACK;
        }
        let resp = self
            .with_token(self.http.get(url))
            .timeout(timeout)
            .send()
            .await?;
        let status = resp.status();
        let index = resp
            .headers()
            .get("X-Consul-Index")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok());
        if status.as_u16() == 404 {
            return Ok(KvList {
                index: index.unwrap_or(0),
                entries: Vec::new(),
            });
        }
        if !status.is_success() {
            return Err(Self::status_err(status.as_u16()));
        }
        let index = index.ok_or_else(|| ConsulError::Bad("missing X-Consul-Index".into()))?;
        let raw: Vec<RawEntry> = resp.json().await?;
        let mut entries = Vec::with_capacity(raw.len());
        for r in raw {
            let value = match r.value {
                Some(v) => STANDARD
                    .decode(v)
                    .map_err(|e| ConsulError::Bad(e.to_string()))?,
                None => Vec::new(),
            };
            entries.push(KvEntry {
                key: r.key,
                value,
                flags: r.flags,
                modify_index: r.modify_index,
            });
        }
        Ok(KvList { index, entries })
    }

    /// Write `key` if its modify index is `cas` (`0` means only if absent). `false` on conflict.
    pub async fn cas_put(
        &self,
        key: &str,
        value: &[u8],
        flags: u64,
        cas: u64,
    ) -> Result<bool, ConsulError> {
        let mut url = self.kv_url(key)?;
        url.query_pairs_mut()
            .append_pair("cas", &cas.to_string())
            .append_pair("flags", &flags.to_string());
        let resp = self
            .with_token(self.http.put(url))
            .timeout(PLAIN_TIMEOUT)
            .body(value.to_vec())
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(Self::status_err(resp.status().as_u16()));
        }
        Ok(resp.text().await?.trim() == "true")
    }

    pub async fn delete(&self, key: &str) -> Result<(), ConsulError> {
        let resp = self
            .with_token(self.http.delete(self.kv_url(key)?))
            .timeout(PLAIN_TIMEOUT)
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(Self::status_err(resp.status().as_u16()));
        }
        Ok(())
    }

    /// Run `ops` atomically. `false` when a CAS check failed and nothing was applied.
    pub async fn txn(&self, ops: &[TxnOp]) -> Result<bool, ConsulError> {
        let body: Vec<_> = ops.iter().map(TxnOp::to_json).collect();
        let resp = self
            .with_token(self.http.put(self.txn_url()?))
            .timeout(PLAIN_TIMEOUT)
            .json(&body)
            .send()
            .await?;
        match resp.status().as_u16() {
            200 => Ok(true),
            403 => Err(ConsulError::Denied("txn".into())),
            409 => {
                let text = resp.text().await?;
                Self::classify_conflict(&text)
            }
            s => Err(Self::status_err(s)),
        }
    }

    fn status_err(s: u16) -> ConsulError {
        if s == 403 {
            ConsulError::Denied("permission denied".into())
        } else {
            ConsulError::Status(s)
        }
    }

    /// A 409 from `/v1/txn` is a CAS conflict only when every error is an index check. Anything
    /// else (ACL denial, bad op) is an error.
    fn classify_conflict(body: &str) -> Result<bool, ConsulError> {
        let errors = serde_json::from_str::<TxnFailure>(body)
            .ok()
            .and_then(|b| b.errors)
            .filter(|e| !e.is_empty())
            .ok_or_else(|| ConsulError::Bad(format!("txn conflict without errors: {body}")))?;
        let mut all_index = true;
        for e in &errors {
            let w = e.what.to_ascii_lowercase();
            // The key is quoted in the text, so check the index phrase first.
            if w.contains("index is stale") || w.contains("doesn't exist") {
                continue;
            }
            if w.contains("permission denied") || w.contains("acl not found") {
                return Err(ConsulError::Denied(e.what.clone()));
            }
            all_index = false;
        }
        if all_index {
            Ok(false)
        } else {
            Err(ConsulError::Bad(format!("txn refused: {body}")))
        }
    }
}
