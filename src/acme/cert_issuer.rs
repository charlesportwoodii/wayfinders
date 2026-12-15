use async_trait::async_trait;

use super::IssuedCert;
use crate::errors::AcmeError;

/// Gets a certificate for `domains` from a certificate authority.
#[async_trait]
pub trait CertIssuer: Send + Sync {
    async fn issue(&self, domains: &[String]) -> Result<IssuedCert, AcmeError>;
}
