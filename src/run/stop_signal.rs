/// The signals that stop the node: Ctrl-C everywhere, SIGTERM on unix.
pub(super) struct StopSignal;

impl StopSignal {
    /// Resolves when the node is asked to stop.
    #[cfg(unix)]
    pub(super) async fn wait() -> std::io::Result<()> {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => r,
            _ = term.recv() => Ok(()),
        }
    }

    /// Resolves when the node is asked to stop.
    #[cfg(not(unix))]
    pub(super) async fn wait() -> std::io::Result<()> {
        tokio::signal::ctrl_c().await
    }
}
