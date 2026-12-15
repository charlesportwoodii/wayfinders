use std::time::Duration;

use async_trait::async_trait;
use instant_acme::{
    Account, AccountCredentials, ChallengeType, Identifier, NewAccount, NewOrder, OrderStatus,
    RetryPolicy,
};
use rcgen::{CertificateParams, DistinguishedName, KeyPair, PKCS_ECDSA_P256_SHA256};
use url::Url;

use super::{AcmeHttp, CertIssuer, CloudflareDns, IssuedCert, Propagation, TxtRecord};
use crate::consul::Client;
use crate::errors::AcmeError;

/// Runs a DNS-01 order: the ACME account from `acme/account` (or a new one), one TXT record per
/// name in Cloudflare, a propagation check, then a P-256 key and CSR. TXT records are deleted on
/// every path.
pub struct AcmeIssuer {
    client: Client,
    prefix: String,
    email: String,
    directory: Url,
    dns: CloudflareDns,
    propagation: Propagation,
    http: AcmeHttp,
}

impl AcmeIssuer {
    const ORDER_WAIT: Duration = Duration::from_secs(120);

    pub fn new(
        client: Client,
        prefix: String,
        email: String,
        directory: Url,
        dns: CloudflareDns,
        propagation: Propagation,
        http: AcmeHttp,
    ) -> AcmeIssuer {
        AcmeIssuer {
            client,
            prefix,
            email,
            directory,
            dns,
            propagation,
            http,
        }
    }

    /// The stored account, or a new one and its credentials to store.
    async fn account(&self) -> Result<(Account, Option<Vec<u8>>), AcmeError> {
        let builder = Account::builder_with_http(Box::new(self.http.clone()));
        let stored = self
            .client
            .get(&format!("{}acme/account", self.prefix))
            .await?;
        if let Some(entry) = stored {
            let creds: AccountCredentials = serde_json::from_slice(&entry.value).map_err(|e| {
                AcmeError::Order(format!("stored acme account is not readable: {e}"))
            })?;
            let account = builder
                .from_credentials(creds)
                .await
                .map_err(Self::order_err)?;
            return Ok((account, None));
        }
        let contact = format!("mailto:{}", self.email);
        let (account, creds) = builder
            .create(
                &NewAccount {
                    contact: &[&contact],
                    terms_of_service_agreed: true,
                    only_return_existing: false,
                },
                self.directory.to_string(),
                None,
            )
            .await
            .map_err(Self::order_err)?;
        let creds = serde_json::to_vec(&creds)
            .map_err(|e| AcmeError::Order(format!("acme account not serialized: {e}")))?;
        Ok((account, Some(creds)))
    }

    async fn run_order(
        &self,
        account: &Account,
        domains: &[String],
        records: &mut Vec<TxtRecord>,
    ) -> Result<(Vec<u8>, Vec<u8>), AcmeError> {
        let ids: Vec<Identifier> = domains.iter().map(|d| Identifier::Dns(d.clone())).collect();
        let mut order = account
            .new_order(&NewOrder::new(&ids))
            .await
            .map_err(Self::order_err)?;

        let mut auths = order.authorizations();
        while let Some(auth) = auths.next().await {
            let mut auth = auth.map_err(Self::order_err)?;
            if auth.status == instant_acme::AuthorizationStatus::Valid {
                continue;
            }
            let mut challenge = auth
                .challenge(ChallengeType::Dns01)
                .ok_or_else(|| AcmeError::Order("no dns-01 challenge offered".into()))?;
            let name = format!(
                "_acme-challenge.{}",
                challenge.identifier().to_string().trim_start_matches("*.")
            );
            let value = challenge.key_authorization().dns_value();
            records.push(self.dns.create_txt(&name, &value).await?);
            self.propagation.wait_for_txt(&name, &value).await?;
            challenge.set_ready().await.map_err(Self::order_err)?;
        }

        let retry = RetryPolicy::new().timeout(Self::ORDER_WAIT);
        let status = order.poll_ready(&retry).await.map_err(Self::order_err)?;
        if status != OrderStatus::Ready {
            return Err(AcmeError::Order(format!("order is {status:?}, not ready")));
        }

        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
            .map_err(|e| AcmeError::Order(e.to_string()))?;
        let mut params = CertificateParams::new(domains.to_vec())
            .map_err(|e| AcmeError::Order(e.to_string()))?;
        params.distinguished_name = DistinguishedName::new();
        let csr = params
            .serialize_request(&key)
            .map_err(|e| AcmeError::Order(e.to_string()))?;
        order
            .finalize_csr(csr.der())
            .await
            .map_err(Self::order_err)?;
        let chain = order
            .poll_certificate(&retry)
            .await
            .map_err(Self::order_err)?;
        Ok((chain.into_bytes(), key.serialize_pem().into_bytes()))
    }

    fn order_err(e: instant_acme::Error) -> AcmeError {
        AcmeError::Order(e.to_string())
    }
}

#[async_trait]
impl CertIssuer for AcmeIssuer {
    async fn issue(&self, domains: &[String]) -> Result<IssuedCert, AcmeError> {
        let (account, new_account) = self.account().await?;
        let mut records = Vec::new();
        let result = self.run_order(&account, domains, &mut records).await;
        for rec in &records {
            if let Err(e) = self.dns.delete_txt(rec).await {
                curia::warn!("challenge TXT record not deleted", {
                    "name": rec.name.clone(),
                    "error": e.to_string()
                });
            }
        }
        let (cert_pem, key_pem) = result?;
        Ok(IssuedCert::new(cert_pem, key_pem, new_account))
    }
}
