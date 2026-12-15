use crate::support;

use std::time::Duration;

use rcgen::{KeyPair, PKCS_ECDSA_P256_SHA256};
use support::fake_acme::FakeAcme;
use support::fake_cloudflare::FakeCloudflare;
use support::fake_consul::FakeConsul;
use wayfinder::acme::{AcmeHttp, AcmeIssuer, CertIssuer, CloudflareDns, Propagation};
use wayfinder::consul::Client;
use wayfinder::tls::{CertInfo, CertStore};

const NAME: &str = "dns.example.test";

struct Rig {
    consul: FakeConsul,
    cloudflare: FakeCloudflare,
    acme: FakeAcme,
}

impl Rig {
    async fn start() -> Rig {
        let cloudflare = FakeCloudflare::start(&["example.test"]).await;
        let acme = FakeAcme::start(cloudflare.txt_lookup()).await;
        Rig {
            consul: FakeConsul::start().await,
            cloudflare,
            acme,
        }
    }

    fn issuer(&self, propagation_timeout: Duration) -> AcmeIssuer {
        wayfinder::tls::RingProvider::install();
        let http = reqwest::Client::new();
        AcmeIssuer::new(
            Client::new(self.consul.url(), None),
            "wf/".into(),
            "admin@example.test".into(),
            self.acme.directory(),
            CloudflareDns::new(http.clone(), self.cloudflare.api_base(), "token-1".into()),
            Propagation::new(
                http,
                self.cloudflare.doh_url(),
                propagation_timeout,
                Duration::from_millis(50),
            ),
            AcmeHttp::new(Some(vec![self.acme.ca_der()])),
        )
    }
}

#[tokio::test]
async fn issues_chain_for_domains() {
    let rig = Rig::start().await;
    let issued = rig
        .issuer(Duration::from_secs(2))
        .issue(&[NAME.to_string()])
        .await
        .unwrap();
    assert_eq!(
        CertInfo::parse(&issued.cert_pem).unwrap().names,
        vec![NAME.to_string()]
    );
    let key = KeyPair::from_pem(std::str::from_utf8(&issued.key_pem).unwrap()).unwrap();
    assert!(key.is_compatible(&PKCS_ECDSA_P256_SHA256));
    CertStore::empty()
        .install_pem(&issued.cert_pem, &issued.key_pem)
        .unwrap();
    assert!(issued.account.is_some());
    assert_eq!(rig.acme.orders(), 1);
}

#[tokio::test]
async fn reuses_stored_account() {
    let rig = Rig::start().await;
    let first = rig
        .issuer(Duration::from_secs(2))
        .issue(&[NAME.to_string()])
        .await
        .unwrap();
    let c = Client::new(rig.consul.url(), None);
    assert!(
        c.cas_put("wf/acme/account", &first.account.unwrap(), 0, 0)
            .await
            .unwrap()
    );

    let second = rig
        .issuer(Duration::from_secs(2))
        .issue(&[NAME.to_string()])
        .await
        .unwrap();
    assert!(second.account.is_none());
    assert_eq!(rig.acme.new_account_calls(), 1);
    assert_eq!(rig.acme.orders(), 2);
}

#[tokio::test]
async fn records_deleted_after_success() {
    let rig = Rig::start().await;
    rig.issuer(Duration::from_secs(2))
        .issue(&[NAME.to_string()])
        .await
        .unwrap();
    assert!(rig.cloudflare.records().is_empty());
    assert!(rig.cloudflare.tokens().len() >= 3);
}

#[tokio::test]
async fn records_deleted_after_propagation_timeout() {
    let rig = Rig::start().await;
    rig.cloudflare.set_visible_after(None);
    let e = rig
        .issuer(Duration::from_millis(300))
        .issue(&[NAME.to_string()])
        .await
        .err()
        .expect("issuance must fail when the record never shows");
    assert!(e.to_string().contains("propagation"), "{e}");
    assert!(rig.cloudflare.records().is_empty());
}
