use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::time::Instant;

use super::{OnChange, SyncOptions, SyncStatus};
use crate::consul::{Client, TxnOp};
use crate::dns::SharedSnapshot;
use crate::store::{Applier, LocalCopy, SeenMap};

/// Shortest blocking wait, so a status timer that is already due does not spin.
const MIN_WAIT: Duration = Duration::from_millis(50);

pub(super) struct Run {
    client: Client,
    prefix: String,
    node_name: String,
    local: LocalCopy,
    snapshot: SharedSnapshot,
    on_change: OnChange,
    opts: SyncOptions,
    status: Arc<Mutex<SyncStatus>>,
}

impl Run {
    pub(super) fn new(
        client: Client,
        prefix: String,
        node_name: String,
        local: LocalCopy,
        snapshot: SharedSnapshot,
        on_change: OnChange,
        opts: SyncOptions,
    ) -> Run {
        Run {
            client,
            prefix,
            node_name,
            local,
            snapshot,
            on_change,
            opts,
            status: Arc::new(Mutex::new(SyncStatus::default())),
        }
    }

    pub(super) fn status(&self) -> Arc<Mutex<SyncStatus>> {
        self.status.clone()
    }

    pub(super) async fn run(self) {
        // DNS answers from the local copy first, before Consul is contacted.
        match self.local.load() {
            Ok(Some(s)) => {
                self.snapshot.store(Arc::new(s));
                (self.on_change)(&self.snapshot.load());
            }
            Ok(None) => {}
            Err(e) => curia::warn!("local copy not loaded", { "error": e.to_string() }),
        }

        let mut index = 0u64;
        let mut sig: Option<u64> = None;
        let mut seen = SeenMap::new();
        let mut backoff = self.opts.backoff_start;
        let mut next_status = Instant::now() + self.opts.node_status_every;
        loop {
            // The wait ends by itself at the next status write time, so a query is never cut
            // short and an index that fell behind is noticed when the wait ends.
            let until_status = next_status.saturating_duration_since(Instant::now());
            let wait =
                (index > 0).then(|| (index, self.opts.max_wait.min(until_status).max(MIN_WAIT)));
            let result = self.client.list(&self.prefix, wait).await;
            if Instant::now() >= next_status {
                if index > 0 {
                    self.write_node_status(index);
                }
                next_status = Instant::now() + self.opts.node_status_every;
            }
            let list = match result {
                Ok(l) => l,
                Err(e) => {
                    curia::warn!("consul sync failed, keeping current data", { "error": e.to_string() });
                    self.status.lock().unwrap().consul_ok = false;
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(self.opts.backoff_max);
                    continue;
                }
            };
            backoff = self.opts.backoff_start;
            if list.index < index {
                // Consul restarted or was restored: the old index means nothing. Read in full.
                index = 0;
                sig = None;
                continue;
            }
            let new_sig = Applier::data_signature(&list, &self.prefix);
            let mut applied = false;
            let mut problems = None;
            if sig != Some(new_sig) {
                let current = self.snapshot.load_full();
                let out =
                    Applier::apply_seen(&current, &list, &self.prefix, SystemTime::now(), &seen);
                seen = out.seen;
                if out.changed {
                    let next = Arc::new(out.snapshot);
                    self.snapshot.store(next.clone());
                    if let Err(e) = self.local.save(&next) {
                        curia::warn!("local copy not saved", { "error": e.to_string() });
                    }
                    (self.on_change)(&next);
                }
                for p in &out.problems {
                    curia::warn!("change held", {
                        "key": p.key.clone(),
                        "kind": format!("{:?}", p.kind),
                        "detail": p.detail.clone(),
                    });
                }
                problems = Some(out.problems);
                sig = Some(new_sig);
                applied = true;
            }
            index = list.index.max(1);
            {
                let mut st = self.status.lock().unwrap();
                st.consul_ok = true;
                st.last_sync = Some(SystemTime::now());
                st.index = index;
                if let Some(p) = problems {
                    st.problems = p;
                }
            }
            if applied {
                self.write_node_status(index);
                next_status = Instant::now() + self.opts.node_status_every;
            }
        }
    }

    /// Fire and forget: a slow or dead Consul must never hold up the sync loop.
    fn write_node_status(&self, applied_index: u64) {
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let body = serde_json::json!({
            "applied_index": applied_index,
            "at": at,
            "version": env!("CARGO_PKG_VERSION"),
        });
        let op = TxnOp::Set {
            key: format!("{}nodes/{}", self.prefix, self.node_name),
            value: body.to_string().into_bytes(),
            flags: 0,
        };
        let client = self.client.clone();
        tokio::spawn(async move {
            if let Err(e) = client.txn(&[op]).await {
                curia::debug!("node status not written", { "error": e.to_string() });
            }
        });
    }
}
