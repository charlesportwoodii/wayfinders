use std::time::Duration;

use serde_json::Value;
use url::Url;

use crate::errors::AcmeError;

/// Waits until a DoH resolver returns a TXT value, before the certificate authority is asked to
/// look. A failed validation spends the whole order.
pub struct Propagation {
    http: reqwest::Client,
    doh_url: Url,
    timeout: Duration,
    every: Duration,
}

impl Propagation {
    pub const DEFAULT_DOH: &'static str = "https://cloudflare-dns.com/dns-query";
    const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

    pub fn new(
        http: reqwest::Client,
        doh_url: Url,
        timeout: Duration,
        every: Duration,
    ) -> Propagation {
        Propagation {
            http,
            doh_url,
            timeout,
            every,
        }
    }

    pub async fn wait_for_txt(&self, name: &str, value: &str) -> Result<(), AcmeError> {
        let deadline = tokio::time::Instant::now() + self.timeout;
        loop {
            if self.visible(name, value).await {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(AcmeError::Propagation(format!(
                    "{name} did not show the challenge value within {}s",
                    self.timeout.as_secs()
                )));
            }
            tokio::time::sleep(self.every).await;
        }
    }

    async fn visible(&self, name: &str, value: &str) -> bool {
        let mut url = self.doh_url.clone();
        url.query_pairs_mut()
            .append_pair("name", name)
            .append_pair("type", "TXT");
        let Ok(resp) = self
            .http
            .get(url)
            .header("accept", "application/dns-json")
            .timeout(Self::REQUEST_TIMEOUT)
            .send()
            .await
        else {
            return false;
        };
        let Ok(body) = resp.json::<Value>().await else {
            return false;
        };
        body["Answer"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a["data"].as_str())
            .any(|data| data.trim_matches('"') == value)
    }
}
