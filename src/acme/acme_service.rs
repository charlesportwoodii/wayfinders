use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::task::JoinHandle;

use super::{AcmeStatus, AcmeTiming, Backoff, CertIssuer, CheckOutcome, IssuedCert, RenewalWindow};
use crate::consul::{Client, SessionRequest, TxnOp};
use crate::errors::AcmeError;
use crate::tls::{CertInfo, CertStore};

/// Checks the shared certificate on this node's own schedule. When it is due, the node that
/// takes the `acme/lock` session lock issues a new one and writes it, while it holds the lock.
pub struct AcmeService {
    client: Client,
    prefix: String,
    node_name: String,
    domains: Vec<String>,
    issuer: Arc<dyn CertIssuer>,
    timing: AcmeTiming,
    status: Arc<AcmeStatus>,
}

impl AcmeService {
    pub fn new(
        client: Client,
        prefix: String,
        node_name: String,
        domains: Vec<String>,
        issuer: Arc<dyn CertIssuer>,
        timing: AcmeTiming,
        status: Arc<AcmeStatus>,
    ) -> AcmeService {
        AcmeService {
            client,
            prefix,
            node_name,
            domains,
            issuer,
            timing,
            status,
        }
    }

    /// The first check after a random wait up to `first_check_max`, then one every
    /// `check_every` plus a random part. After a failure, the next check is at the shared
    /// backoff time if that is sooner.
    pub fn spawn(self) -> JoinHandle<()> {
        tokio::spawn(async move {
            tokio::time::sleep(Self::random_up_to(self.timing.first_check_max)).await;
            loop {
                self.check_once().await;
                tokio::time::sleep(self.next_wait()).await;
            }
        })
    }

    pub async fn check_once(&self) -> CheckOutcome {
        self.status.set_retry_at(None);
        let outcome = self
            .check()
            .await
            .unwrap_or_else(|e| CheckOutcome::Failed(e.to_string()));
        // A failure that wrote no shared backoff (Consul not ready, lock lost) retries soon,
        // not at the next 12-hour check.
        if matches!(outcome, CheckOutcome::Failed(_)) && self.status.retry_at().is_none() {
            self.status
                .set_retry_at(Some(SystemTime::now() + self.timing.backoff_start));
        }
        self.status.record(&outcome, SystemTime::now());
        self.log(&outcome);
        outcome
    }

    async fn check(&self) -> Result<CheckOutcome, AcmeError> {
        if let Some(outcome) = self.precheck().await? {
            return Ok(outcome);
        }
        let req = SessionRequest::new(
            format!("wayfinder-acme-{}", self.node_name),
            self.timing.session_ttl,
            self.timing.lock_delay,
        );
        let session = self.client.session_create(&req).await?;
        let result = self.locked(&session).await;
        if let Err(e) = self.client.release(&self.key("acme/lock"), &session).await {
            curia::debug!("renewal lock not released", { "error": e.to_string() });
        }
        if let Err(e) = self.client.session_destroy(&session).await {
            curia::debug!("renewal session not destroyed", { "error": e.to_string() });
        }
        result
    }

    /// `Some` when nothing is to be issued now.
    async fn precheck(&self) -> Result<Option<CheckOutcome>, AcmeError> {
        let now = SystemTime::now();
        let info = self.stored_cert().await?;
        if let Some(info) = &info
            && !RenewalWindow::covers(info, &self.domains)
        {
            return Ok(Some(CheckOutcome::NamesDiffer));
        }
        if !RenewalWindow::is_due(info.as_ref(), now) {
            return Ok(Some(CheckOutcome::NotDue));
        }
        if let Some(b) = self.backoff().await?
            && !b.allows(now)
        {
            self.status
                .set_retry_at(Some(UNIX_EPOCH + Duration::from_millis(b.next_at_ms)));
            return Ok(Some(CheckOutcome::BackingOff));
        }
        Ok(None)
    }

    async fn locked(&self, session: &str) -> Result<CheckOutcome, AcmeError> {
        let lock = self.key("acme/lock");
        if !self
            .client
            .acquire(&lock, self.node_name.as_bytes(), session)
            .await?
        {
            return Ok(CheckOutcome::LockBusy);
        }
        // Another node may have renewed, or failed, between the first look and the lock.
        match self.precheck().await? {
            Some(CheckOutcome::NotDue) => return Ok(CheckOutcome::RenewedByOther),
            Some(outcome) => return Ok(outcome),
            None => {}
        }
        let renew = self.spawn_renew(session.to_owned());
        let issued = self.issuer.issue(&self.domains).await;
        renew.abort();
        let result = match issued {
            Ok(cert) => self.write(session, cert).await,
            Err(e) => Err(e),
        };
        if let Err(e) = &result
            && !matches!(e, AcmeError::LockLost)
        {
            self.write_backoff(session, e).await;
        }
        result
    }

    /// Write the pair, the issuer record and the account in one transaction that fails unless
    /// this session still holds the lock.
    async fn write(&self, session: &str, cert: IssuedCert) -> Result<CheckOutcome, AcmeError> {
        CertStore::empty().install_pem(&cert.cert_pem, &cert.key_pem)?;
        let issued =
            serde_json::json!({ "node": self.node_name, "at_ms": Self::ms(SystemTime::now()) });
        let mut ops = vec![
            TxnOp::CheckSession {
                key: self.key("acme/lock"),
                session: session.to_owned(),
            },
            TxnOp::Set {
                key: self.key("tls/cert"),
                value: cert.cert_pem,
                flags: 0,
            },
            TxnOp::Set {
                key: self.key("tls/key"),
                value: cert.key_pem,
                flags: 0,
            },
            TxnOp::Set {
                key: self.key("acme/issued"),
                value: issued.to_string().into_bytes(),
                flags: 0,
            },
        ];
        if let Some(account) = cert.account {
            ops.push(TxnOp::Set {
                key: self.key("acme/account"),
                value: account,
                flags: 0,
            });
        }
        ops.push(TxnOp::Delete {
            key: self.key("acme/backoff"),
        });
        if self.client.txn(&ops).await? {
            Ok(CheckOutcome::Issued)
        } else {
            Err(AcmeError::LockLost)
        }
    }

    async fn write_backoff(&self, session: &str, error: &AcmeError) {
        let prev = self.backoff().await.ok().flatten();
        let next = Backoff::after_failure(
            prev.as_ref(),
            SystemTime::now(),
            &self.timing,
            error.to_string(),
            self.node_name.clone(),
        );
        let Ok(body) = serde_json::to_vec(&next) else {
            return;
        };
        let ops = [
            TxnOp::CheckSession {
                key: self.key("acme/lock"),
                session: session.to_owned(),
            },
            TxnOp::Set {
                key: self.key("acme/backoff"),
                value: body,
                flags: 0,
            },
        ];
        match self.client.txn(&ops).await {
            Ok(true) => self
                .status
                .set_retry_at(Some(UNIX_EPOCH + Duration::from_millis(next.next_at_ms))),
            Ok(false) => curia::warn!("renewal backoff not written: the lock was lost"),
            Err(e) => {
                curia::warn!("renewal backoff not written", { "error": e.to_string() })
            }
        }
    }

    async fn stored_cert(&self) -> Result<Option<CertInfo>, AcmeError> {
        let Some(entry) = self.client.get(&self.key("tls/cert")).await? else {
            return Ok(None);
        };
        match CertInfo::parse(&entry.value) {
            Ok(info) => Ok(Some(info)),
            Err(e) => {
                curia::warn!("certificate in consul is not readable", { "error": e.to_string() });
                Ok(None)
            }
        }
    }

    async fn backoff(&self) -> Result<Option<Backoff>, AcmeError> {
        let Some(entry) = self.client.get(&self.key("acme/backoff")).await? else {
            return Ok(None);
        };
        match serde_json::from_slice::<Backoff>(&entry.value) {
            Ok(b) => Ok(Some(b)),
            Err(e) => {
                curia::warn!("renewal backoff in consul is not readable", { "error": e.to_string() });
                Ok(None)
            }
        }
    }

    /// Keep the session alive while the issuer runs. Stops when the session is gone.
    fn spawn_renew(&self, session: String) -> JoinHandle<()> {
        let client = self.client.clone();
        let every = self.timing.session_renew_every;
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                match client.session_renew(&session).await {
                    Ok(true) => {}
                    Ok(false) => {
                        curia::warn!("renewal session ended during issuance");
                        return;
                    }
                    Err(e) => {
                        curia::debug!("renewal session not renewed", { "error": e.to_string() })
                    }
                }
            }
        })
    }

    fn next_wait(&self) -> Duration {
        let normal = self.timing.check_every + Self::random_up_to(self.timing.check_jitter_max);
        match self.status.retry_at() {
            Some(at) => {
                let until = at.duration_since(SystemTime::now()).unwrap_or_default();
                normal.min(until + Self::random_up_to(self.timing.first_check_max))
            }
            None => normal,
        }
    }

    fn log(&self, outcome: &CheckOutcome) {
        let domains = self.domains.join(", ");
        match outcome {
            CheckOutcome::NotDue => {}
            CheckOutcome::NamesDiffer => curia::warn!(
                "certificate in consul does not hold exactly the acme domains; not reissuing",
                { "domains": domains }
            ),
            CheckOutcome::BackingOff => {
                curia::info!("certificate due; waiting for the shared backoff", { "domains": domains })
            }
            CheckOutcome::LockBusy => {
                curia::info!("certificate due; another node is renewing", { "domains": domains })
            }
            CheckOutcome::RenewedByOther => {
                curia::info!("certificate renewed by another node", { "domains": domains })
            }
            CheckOutcome::Issued => {
                curia::info!("certificate issued and stored in consul", { "domains": domains })
            }
            CheckOutcome::Failed(e) => curia::warn!("certificate renewal failed", {
                "domains": domains,
                "error": e.clone()
            }),
        }
    }

    fn key(&self, name: &str) -> String {
        format!("{}{name}", self.prefix)
    }

    fn ms(t: SystemTime) -> u64 {
        t.duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    fn random_up_to(max: Duration) -> Duration {
        let ms = max.as_millis() as u64;
        if ms == 0 {
            return Duration::ZERO;
        }
        Duration::from_millis(getrandom::u64().unwrap_or(0) % (ms + 1))
    }
}
