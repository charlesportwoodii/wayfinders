use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

/// Sends a message when its task ends for any reason (end, panic or abort) unless the
/// shutdown token was cancelled first. The receiver turns it into a non-zero exit.
pub(crate) struct EndGuard {
    pub(crate) tx: UnboundedSender<String>,
    pub(crate) cancel: Option<CancellationToken>,
    pub(crate) what: String,
}

impl EndGuard {
    pub(crate) fn new(
        tx: UnboundedSender<String>,
        cancel: Option<CancellationToken>,
        what: String,
    ) -> EndGuard {
        EndGuard { tx, cancel, what }
    }
}

impl Drop for EndGuard {
    fn drop(&mut self) {
        if self.cancel.as_ref().is_none_or(|c| !c.is_cancelled()) {
            let _ = self.tx.send(self.what.clone());
        }
    }
}
