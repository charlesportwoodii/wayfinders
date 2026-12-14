use std::net::SocketAddr;

use tokio::sync::mpsc::UnboundedReceiver;

use super::tasks::Tasks;
use crate::config::ListenerKind;
use crate::dns::DnsServer;

/// A started node. Dropping it stops everything.
pub struct Running {
    dns: DnsServer,
    addrs: Vec<(ListenerKind, SocketAddr)>,
    fatal: UnboundedReceiver<String>,
    _tasks: Tasks,
}

impl Running {
    pub(super) fn new(
        dns: DnsServer,
        addrs: Vec<(ListenerKind, SocketAddr)>,
        fatal: UnboundedReceiver<String>,
        tasks: Tasks,
    ) -> Running {
        Running {
            dns,
            addrs,
            fatal,
            _tasks: tasks,
        }
    }

    /// Resolves with a message when a DNS listener or the HTTPS server ends without a stop
    /// request. The caller must then stop and exit non-zero so the service manager restarts it.
    pub async fn fatal(&mut self) -> String {
        match self.fatal.recv().await {
            Some(m) => m,
            None => std::future::pending().await,
        }
    }

    /// Stop one DNS listener task, as if its transport died. For tests.
    #[doc(hidden)]
    pub fn kill_dns_listener(&self, index: usize) {
        self.dns.kill_listener(index);
    }

    /// Every listener with its bound address: DNS listeners first, then HTTPS.
    pub fn local_addrs(&self) -> Vec<(ListenerKind, SocketAddr)> {
        self.addrs.clone()
    }

    /// Stop the HTTPS servers only. DNS and the syncer keep running. For tests of that promise.
    #[doc(hidden)]
    pub fn stop_https(&self) {
        for t in &self._tasks.https {
            t.abort();
        }
    }

    /// Stop accepting and wait for the DNS listeners to finish.
    pub async fn shutdown(self) {
        let Running { dns, _tasks, .. } = self;
        drop(_tasks);
        dns.shutdown().await;
    }
}
