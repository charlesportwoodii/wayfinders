//! The syncer: watches the KV prefix and keeps the snapshot and local copy current.
//!
//! DNS data never depends on Consul being up: the local copy is loaded and swapped in before
//! the first request, and every Consul error only marks `consul_ok = false` and backs off.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::apply::{Problem, SeenMap, apply_seen, data_signature};
use super::local::LocalCopy;
use crate::consul::{Client, TxnOp};
use crate::dns::snapshot::{SharedSnapshot, Snapshot};

#[derive(Debug, Clone, Default)]
pub struct SyncStatus {
    pub consul_ok: bool,
    pub last_sync: Option<SystemTime>,
    pub index: u64,
    pub problems: Vec<Problem>,
}

/// Timing knobs. `Default` is the production setting; tests use shorter values.
#[derive(Debug, Clone)]
pub struct SyncOptions {
    /// How often `nodes/<node_name>` is rewritten.
    pub node_status_every: Duration,
    /// Wait time of one blocking query.
    pub max_wait: Duration,
    /// First retry delay after a Consul error. It doubles up to `backoff_max`.
    pub backoff_start: Duration,
    pub backoff_max: Duration,
}

impl Default for SyncOptions {
    fn default() -> Self {
        SyncOptions {
            node_status_every: Duration::from_secs(30),
            max_wait: Duration::from_secs(60),
            backoff_start: Duration::from_secs(1),
            backoff_max: Duration::from_secs(30),
        }
    }
}

/// Shortest blocking wait, so a status timer that is already due does not spin.
const MIN_WAIT: Duration = Duration::from_millis(50);

pub type OnChange = Arc<dyn Fn(&Snapshot) + Send + Sync>;

pub struct SyncHandle {
    status: Arc<Mutex<SyncStatus>>,
    task: JoinHandle<()>,
}

impl SyncHandle {
    /// Stop the syncer now, even while other holders keep this handle alive.
    pub fn stop(&self) {
        self.task.abort();
    }

    pub fn status(&self) -> SyncStatus {
        self.status.lock().unwrap().clone()
    }
}

impl Drop for SyncHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct Syncer;

impl Syncer {
    pub fn spawn(
        client: Client,
        prefix: String,
        node_name: String,
        local: LocalCopy,
        snapshot: SharedSnapshot,
        on_change: OnChange,
    ) -> SyncHandle {
        Self::spawn_with(
            client,
            prefix,
            node_name,
            local,
            snapshot,
            on_change,
            SyncOptions::default(),
        )
    }

    pub fn spawn_with(
        client: Client,
        prefix: String,
        node_name: String,
        local: LocalCopy,
        snapshot: SharedSnapshot,
        on_change: OnChange,
        opts: SyncOptions,
    ) -> SyncHandle {
        let status = Arc::new(Mutex::new(SyncStatus::default()));
        let run = Run {
            client,
            prefix,
            node_name,
            local,
            snapshot,
            on_change,
            opts,
            status: status.clone(),
        };
        let task = tokio::spawn(run.run());
        SyncHandle { status, task }
    }
}

struct Run {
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
    async fn run(self) {
        // DNS answers from the local copy first, before Consul is contacted.
        match self.local.load() {
            Ok(Some(s)) => {
                self.snapshot.store(Arc::new(s));
                (self.on_change)(&self.snapshot.load());
            }
            Ok(None) => {}
            Err(e) => tracing::warn!("local copy not loaded: {e}"),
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
                    tracing::warn!("consul sync failed, keeping current data: {e}");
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
            let new_sig = data_signature(&list, &self.prefix);
            let mut applied = false;
            let mut problems = None;
            if sig != Some(new_sig) {
                let current = self.snapshot.load_full();
                let out = apply_seen(&current, &list, &self.prefix, SystemTime::now(), &seen);
                seen = out.seen;
                if out.changed {
                    let next = Arc::new(out.snapshot);
                    self.snapshot.store(next.clone());
                    if let Err(e) = self.local.save(&next) {
                        tracing::warn!("local copy not saved: {}", e);
                    }
                    (self.on_change)(&next);
                }
                for p in &out.problems {
                    tracing::warn!("{}: {:?}: {}", p.key, p.kind, p.detail);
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
                tracing::debug!("node status not written: {e}");
            }
        });
    }
}
