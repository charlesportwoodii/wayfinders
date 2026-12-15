use rustls::pki_types::CertificateDer;
use url::Url;

use crate::acme::{AcmeTiming, CloudflareDns, Propagation};

/// Where a node's ACME service sends its requests, and how fast it works. Nodes use `default()`;
/// tests point these at fakes.
#[derive(Clone)]
pub struct RuntimeUrls {
    pub cloudflare_api: Url,
    pub doh: Url,
    /// `None` trusts the webpki roots for the ACME directory.
    pub acme_roots: Option<Vec<CertificateDer<'static>>>,
    pub timing: AcmeTiming,
}

impl Default for RuntimeUrls {
    fn default() -> RuntimeUrls {
        RuntimeUrls {
            cloudflare_api: Url::parse(CloudflareDns::DEFAULT_API_BASE)
                .expect("the Cloudflare API URL parses"),
            doh: Url::parse(Propagation::DEFAULT_DOH).expect("the DoH URL parses"),
            acme_roots: None,
            timing: AcmeTiming::default(),
        }
    }
}
