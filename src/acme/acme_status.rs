use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use super::CheckOutcome;

/// The last renewal check on this node, for the Status page.
#[derive(Default)]
pub struct AcmeStatus {
    last_error: Mutex<Option<String>>,
    last_outcome_at: Mutex<Option<SystemTime>>,
    retry_at: Mutex<Option<SystemTime>>,
}

impl AcmeStatus {
    pub fn new_shared() -> Arc<AcmeStatus> {
        Arc::new(AcmeStatus::default())
    }

    /// The error of the last failed check, until a later check issues or finds nothing due.
    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().unwrap().clone()
    }

    pub fn last_outcome_at(&self) -> Option<SystemTime> {
        *self.last_outcome_at.lock().unwrap()
    }

    pub(super) fn record(&self, outcome: &CheckOutcome, at: SystemTime) {
        *self.last_outcome_at.lock().unwrap() = Some(at);
        let mut last_error = self.last_error.lock().unwrap();
        match outcome {
            CheckOutcome::Failed(e) => *last_error = Some(e.clone()),
            CheckOutcome::Issued | CheckOutcome::NotDue | CheckOutcome::RenewedByOther => {
                *last_error = None
            }
            _ => {}
        }
    }

    /// When this node checks again early, after a failure or a shared backoff; `None` means the
    /// normal schedule.
    pub fn retry_at(&self) -> Option<SystemTime> {
        *self.retry_at.lock().unwrap()
    }

    pub(super) fn set_retry_at(&self, at: Option<SystemTime>) {
        *self.retry_at.lock().unwrap() = at;
    }
}
