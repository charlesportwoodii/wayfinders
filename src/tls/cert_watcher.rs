use std::sync::Weak;
use std::time::Duration;

use super::{CertStore, Stamp};

/// Polls the certificate files of one store and reloads the pair when either changes.
pub(super) struct CertWatcher {
    store: Weak<CertStore>,
    interval: Duration,
    seen: Stamp,
}

impl CertWatcher {
    pub(super) fn new(store: Weak<CertStore>, interval: Duration, seen: Stamp) -> CertWatcher {
        CertWatcher {
            store,
            interval,
            seen,
        }
    }

    pub(super) async fn run(mut self) {
        let mut tick = tokio::time::interval(self.interval);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // The first tick is immediate
        tick.tick().await;
        let mut failed: Option<Stamp> = None;
        loop {
            tick.tick().await;
            let Some(store) = self.store.upgrade() else {
                return;
            };
            let now = store.stamp().await;
            if now == self.seen {
                continue;
            }
            match store.reload() {
                Ok(()) => {
                    curia::info!("reloaded TLS certificate", {
                        "cert": store.paths.cert.display().to_string()
                    });
                    self.seen = now;
                    failed = None;
                }
                Err(e) => {
                    // Not recorded in `seen`, so a coarse file clock cannot hide the fixed file.
                    if failed != Some(now) {
                        curia::warn!("keeping the old TLS certificate", {
                            "error": e.to_string()
                        });
                        failed = Some(now);
                    }
                }
            }
        }
    }
}
