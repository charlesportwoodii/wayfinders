use std::future::Future;

use crate::errors::ApiError;

/// Runs a read-change-save cycle against a CAS write.
pub struct SaveLoop;

impl SaveLoop {
    /// Tries without `If-Match`; a lost CAS reads again and tries again.
    pub const TRIES: usize = 3;

    /// `attempt` reads the current value, applies the change and saves it with CAS once. It
    /// returns `Ok(None)` when the CAS lost. With `if_match` the first loss is a 412; without,
    /// the cycle runs up to `TRIES` times, then 409.
    pub async fn run<T, F, Fut>(if_match: Option<u64>, mut attempt: F) -> Result<T, ApiError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<Option<T>, ApiError>>,
    {
        let tries = if if_match.is_some() { 1 } else { Self::TRIES };
        for _ in 0..tries {
            if let Some(done) = attempt().await? {
                return Ok(done);
            }
        }
        Err(match if_match {
            Some(_) => ApiError::Precondition,
            None => ApiError::Conflict(format!(
                "the value kept changing on another node; gave up after {} tries",
                Self::TRIES
            )),
        })
    }
}
