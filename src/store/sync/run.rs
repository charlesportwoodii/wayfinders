use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::time::Instant;

use super::{OnChange, OnHeartbeat, OnTls, SyncOptions, SyncStatus};
use crate::consul::{Client, KvList, TxnOp};
use crate::dns::SharedSnapshot;
use crate::metrics::labels::HeldReason;
use crate::store::{Applier, LocalCopy, Problem, SeenMap};
use crate::tokens::TokenStore;

/// Shortest blocking wait, so a status timer that is already due does not spin.
const MIN_WAIT: Duration = Duration::from_millis(50);

pub(super) struct Run {
    client: Client,
    prefix: String,
    node_name: String,
    local: LocalCopy,
    snapshot: SharedSnapshot,
    on_change: OnChange,
    on_tls: OnTls,
    tokens: Arc<TokenStore>,
    opts: SyncOptions,
    status: Arc<Mutex<SyncStatus>>,
    heartbeat: Arc<Mutex<Option<OnHeartbeat>>>,
}

impl Run {
    /// Heartbeats above this size log a warning. Consul refuses values over 512 KiB.
    const HEARTBEAT_WARN: usize = 256 * 1024;

    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        client: Client,
        prefix: String,
        node_name: String,
        local: LocalCopy,
        snapshot: SharedSnapshot,
        on_change: OnChange,
        on_tls: OnTls,
        tokens: Arc<TokenStore>,
        opts: SyncOptions,
    ) -> Run {
        Run {
            client,
            prefix,
            node_name,
            local,
            snapshot,
            on_change,
            on_tls,
            tokens,
            opts,
            status: Arc::new(Mutex::new(SyncStatus::default())),
            heartbeat: Arc::new(Mutex::new(None)),
        }
    }

    pub(super) fn status(&self) -> Arc<Mutex<SyncStatus>> {
        self.status.clone()
    }

    pub(super) fn heartbeat(&self) -> Arc<Mutex<Option<OnHeartbeat>>> {
        self.heartbeat.clone()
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
        if let Err(e) = self.tokens.load_local() {
            curia::warn!("local token file not loaded", { "error": e.to_string() });
        }

        let mut index = 0u64;
        let mut sig: Option<u64> = None;
        let mut seen = SeenMap::new();
        let mut data_problems: Vec<Problem> = Vec::new();
        let mut tls_seen: Option<(u64, u64)> = None;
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
                tls_seen = None;
                continue;
            }
            self.pass_tls(&list, &mut tls_seen);
            let token_problems = self.tokens.apply(&list, &self.prefix);
            let new_sig = Applier::data_signature(&list, &self.prefix);
            let mut applied = false;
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
                data_problems = out.problems;
                sig = Some(new_sig);
                applied = true;
            }
            index = list.index.max(1);
            {
                let mut st = self.status.lock().unwrap();
                st.consul_ok = true;
                st.last_sync = Some(SystemTime::now());
                st.index = index;
                // A problem counts once, when it first appears, not again on every later apply.
                if applied {
                    let new: Vec<&'static str> = data_problems
                        .iter()
                        .filter(|p| !st.problems.contains(p))
                        .map(|p| HeldReason::of(p.kind).as_str())
                        .collect();
                    for reason in new {
                        *st.held.entry(reason).or_insert(0) += 1;
                    }
                }
                st.problems = data_problems
                    .iter()
                    .chain(&token_problems)
                    .cloned()
                    .collect();
            }
            if applied {
                self.write_node_status(index);
                next_status = Instant::now() + self.opts.node_status_every;
            }
        }
    }

    /// Hand the TLS pair to `on_tls` when the modify index of either key differs from the last
    /// pair handed over. Nothing happens until both keys exist.
    fn pass_tls(&self, list: &KvList, seen: &mut Option<(u64, u64)>) {
        let find = |name: &str| {
            let key = format!("{}tls/{name}", self.prefix);
            list.entries.iter().find(|e| e.key == key)
        };
        let (Some(cert), Some(key)) = (find("cert"), find("key")) else {
            return;
        };
        let now = (cert.modify_index, key.modify_index);
        if *seen == Some(now) {
            return;
        }
        *seen = Some(now);
        (self.on_tls)(&cert.value, &key.value);
    }

    /// Fire and forget: a slow or dead Consul must never hold up the sync loop.
    fn write_node_status(&self, applied_index: u64) {
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let mut body = serde_json::Map::new();
        body.insert("applied_index".into(), applied_index.into());
        body.insert("at".into(), at.into());
        body.insert("version".into(), env!("CARGO_PKG_VERSION").into());
        let extra = self.heartbeat.lock().unwrap().clone();
        if let Some(f) = extra {
            body.extend(f());
        }
        let text = serde_json::Value::Object(body).to_string();
        if text.len() > Self::HEARTBEAT_WARN {
            curia::warn!("heartbeat is large", { "bytes": text.len() as u64, "limit": Self::HEARTBEAT_WARN as u64 });
        }
        let op = TxnOp::Set {
            key: format!("{}nodes/{}", self.prefix, self.node_name),
            value: text.into_bytes(),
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
