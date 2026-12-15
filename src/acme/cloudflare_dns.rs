use std::time::Duration;

use serde_json::{Value, json};
use url::Url;

use super::TxtRecord;
use crate::errors::AcmeError;

/// DNS-01 TXT records through the Cloudflare API. The zone is found from the record name: the
/// longest zone the token can see that the name ends in.
pub struct CloudflareDns {
    http: reqwest::Client,
    api_base: Url,
    token: String,
}

impl CloudflareDns {
    pub const DEFAULT_API_BASE: &'static str = "https://api.cloudflare.com/client/v4/";
    const TTL_SECONDS: u32 = 60;
    const TIMEOUT: Duration = Duration::from_secs(30);

    pub fn new(http: reqwest::Client, api_base: Url, token: String) -> CloudflareDns {
        CloudflareDns {
            http,
            api_base,
            token,
        }
    }

    pub async fn create_txt(&self, name: &str, value: &str) -> Result<TxtRecord, AcmeError> {
        let zone_id = self.zone_for(name).await?;
        let body = self
            .call(
                self.http
                    .post(self.url(&format!("zones/{zone_id}/dns_records"))?)
                    .json(&json!({
                        "type": "TXT",
                        "name": name,
                        "content": value,
                        "ttl": Self::TTL_SECONDS,
                    })),
            )
            .await?;
        let record_id = body["result"]["id"]
            .as_str()
            .ok_or_else(|| AcmeError::Cloudflare(format!("record create gave no id: {body}")))?;
        Ok(TxtRecord::new(
            zone_id,
            record_id.to_owned(),
            name.to_owned(),
        ))
    }

    pub async fn delete_txt(&self, rec: &TxtRecord) -> Result<(), AcmeError> {
        let path = format!("zones/{}/dns_records/{}", rec.zone_id, rec.record_id);
        self.call(self.http.delete(self.url(&path)?)).await?;
        Ok(())
    }

    async fn zone_for(&self, name: &str) -> Result<String, AcmeError> {
        let mut url = self.url("zones")?;
        url.query_pairs_mut().append_pair("per_page", "50");
        let body = self.call(self.http.get(url)).await?;
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        body["result"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|z| Some((z["id"].as_str()?, z["name"].as_str()?.to_ascii_lowercase())))
            .filter(|(_, zone)| name == *zone || name.ends_with(&format!(".{zone}")))
            .max_by_key(|(_, zone)| zone.len())
            .map(|(id, _)| id.to_owned())
            .ok_or_else(|| AcmeError::Cloudflare(format!("no zone the token can see holds {name}")))
    }

    /// Send with the token and return the body. A failed status or `success: false` is an
    /// error that holds Cloudflare's messages.
    async fn call(&self, req: reqwest::RequestBuilder) -> Result<Value, AcmeError> {
        let resp = req
            .bearer_auth(&self.token)
            .timeout(Self::TIMEOUT)
            .send()
            .await
            .map_err(|e| AcmeError::Cloudflare(e.to_string()))?;
        let status = resp.status();
        let body: Value = resp
            .json()
            .await
            .map_err(|e| AcmeError::Cloudflare(format!("status {status}: {e}")))?;
        if status.is_success() && body["success"] == Value::Bool(true) {
            return Ok(body);
        }
        let messages: Vec<&str> = body["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e["message"].as_str())
            .collect();
        Err(AcmeError::Cloudflare(format!(
            "status {status}: {}",
            messages.join("; ")
        )))
    }

    fn url(&self, path: &str) -> Result<Url, AcmeError> {
        self.api_base
            .join(path)
            .map_err(|e| AcmeError::Cloudflare(format!("bad api url: {e}")))
    }
}
