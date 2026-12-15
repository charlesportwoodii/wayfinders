//! A `CertIssuer` that signs a self-signed certificate for the asked names, with no network.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use rcgen::{CertificateParams, KeyPair};
use wayfinder::acme::{CertIssuer, IssuedCert};
use wayfinder::errors::AcmeError;

const DAY: u64 = 86_400;

pub struct FakeIssuer {
    calls: AtomicUsize,
    delay: Duration,
    error: Option<String>,
    hang: bool,
}

impl FakeIssuer {
    pub fn new() -> FakeIssuer {
        FakeIssuer {
            calls: AtomicUsize::new(0),
            delay: Duration::ZERO,
            error: None,
            hang: false,
        }
    }

    pub fn with_delay(mut self, delay: Duration) -> FakeIssuer {
        self.delay = delay;
        self
    }

    pub fn failing(mut self, error: &str) -> FakeIssuer {
        self.error = Some(error.to_owned());
        self
    }

    /// `issue` never returns.
    pub fn hanging(mut self) -> FakeIssuer {
        self.hang = true;
        self
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    /// A certificate and key PEM for `names`, valid from `start_days` to `end_days` days from now.
    pub fn pair(names: &[&str], start_days: i64, end_days: i64) -> (String, String) {
        let mut params =
            CertificateParams::new(names.iter().map(|n| n.to_string()).collect::<Vec<_>>())
                .unwrap();
        let (y, m, d) = Self::ymd(start_days);
        params.not_before = rcgen::date_time_ymd(y, m, d);
        let (y, m, d) = Self::ymd(end_days);
        params.not_after = rcgen::date_time_ymd(y, m, d);
        let key = KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        (cert.pem(), key.serialize_pem())
    }

    fn ymd(days_from_now: i64) -> (i32, u8, u8) {
        use chrono::Datelike;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let t = chrono::DateTime::from_timestamp(now + days_from_now * DAY as i64, 0).unwrap();
        (t.year(), t.month() as u8, t.day() as u8)
    }
}

#[async_trait]
impl CertIssuer for FakeIssuer {
    async fn issue(&self, domains: &[String]) -> Result<IssuedCert, AcmeError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.hang {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(self.delay).await;
        if let Some(e) = &self.error {
            return Err(AcmeError::Order(e.clone()));
        }
        let names: Vec<&str> = domains.iter().map(String::as_str).collect();
        let (cert, key) = Self::pair(&names, -1, 89);
        Ok(IssuedCert::new(
            cert.into_bytes(),
            key.into_bytes(),
            Some(b"account-1".to_vec()),
        ))
    }
}
