use std::net::SocketAddr;
use std::sync::Mutex;

use tokio::sync::watch;

use super::inner::Inner;

/// Watch value: (index, epoch). The epoch grows on restart so waiters wake even if the index fell.
pub struct Shared {
    pub inner: Mutex<Inner>,
    pub tx: watch::Sender<(u64, u64)>,
    pub addr: SocketAddr,
}
