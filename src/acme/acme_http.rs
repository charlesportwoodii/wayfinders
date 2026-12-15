use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::BodyExt;
use instant_acme::{BodyWrapper, BytesResponse, HttpClient};
use rustls::pki_types::CertificateDer;
use rustls::{ClientConfig, RootCertStore};

use crate::tls::RingProvider;

/// The HTTP client instant-acme uses: reqwest over rustls with ring. Tests pass their own roots.
#[derive(Clone)]
pub struct AcmeHttp {
    http: reqwest::Client,
}

impl AcmeHttp {
    const TIMEOUT: Duration = Duration::from_secs(30);

    /// `None` trusts the webpki roots.
    pub fn new(roots: Option<Vec<CertificateDer<'static>>>) -> AcmeHttp {
        RingProvider::install();
        let mut store = RootCertStore::empty();
        match roots {
            Some(certs) => {
                for c in certs {
                    if let Err(e) = store.add(c) {
                        curia::warn!("acme root certificate not added", { "error": e.to_string() });
                    }
                }
            }
            None => store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
        }
        let tls = ClientConfig::builder_with_provider(Arc::new(RingProvider::provider()))
            .with_safe_default_protocol_versions()
            .expect("ring supports the default protocol versions")
            .with_root_certificates(store)
            .with_no_client_auth();
        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .timeout(Self::TIMEOUT)
            .build()
            .expect("a reqwest client with a rustls config builds");
        AcmeHttp { http }
    }

    async fn send(
        http: reqwest::Client,
        req: http::Request<BodyWrapper<Bytes>>,
    ) -> Result<BytesResponse, instant_acme::Error> {
        let (parts, body) = req.into_parts();
        let body = body
            .collect()
            .await
            .map_err(|e| instant_acme::Error::Other(e.into()))?
            .to_bytes();
        let req = reqwest::Request::try_from(http::Request::from_parts(parts, body))
            .map_err(|e| instant_acme::Error::Other(Box::new(e)))?;
        let resp = http
            .execute(req)
            .await
            .map_err(|e| instant_acme::Error::Other(Box::new(e)))?;
        let mut head = http::Response::builder().status(resp.status());
        for (k, v) in resp.headers() {
            head = head.header(k, v);
        }
        let body = resp
            .bytes()
            .await
            .map_err(|e| instant_acme::Error::Other(Box::new(e)))?;
        let (parts, ()) = head
            .body(())
            .map_err(|e| instant_acme::Error::Other(Box::new(e)))?
            .into_parts();
        Ok(BytesResponse {
            parts,
            body: Box::new(body),
        })
    }
}

impl HttpClient for AcmeHttp {
    fn request(
        &self,
        req: http::Request<BodyWrapper<Bytes>>,
    ) -> Pin<Box<dyn Future<Output = Result<BytesResponse, instant_acme::Error>> + Send>> {
        Box::pin(Self::send(self.http.clone(), req))
    }
}
