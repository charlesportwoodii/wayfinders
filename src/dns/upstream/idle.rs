use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::Instant;

/// A byte stream to an upstream (TCP or TLS).
pub(super) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// An open stream kept for the next query.
pub(super) struct Idle {
    pub(super) io: Box<dyn Io>,
    pub(super) since: Instant,
}

impl Idle {
    /// A stream unused for this long is closed instead of reused.
    pub(super) const LIFE: Duration = Duration::from_secs(60);

    pub(super) fn new(io: Box<dyn Io>) -> Idle {
        Idle {
            io,
            since: Instant::now(),
        }
    }
}
