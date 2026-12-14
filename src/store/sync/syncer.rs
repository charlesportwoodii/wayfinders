use std::sync::Arc;

use super::run::Run;
use super::{SyncHandle, SyncOptions};
use crate::consul::Client;
use crate::dns::{SharedSnapshot, Snapshot};
use crate::store::LocalCopy;

pub type OnChange = Arc<dyn Fn(&Snapshot) + Send + Sync>;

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
        let run = Run::new(client, prefix, node_name, local, snapshot, on_change, opts);
        let status = run.status();
        let task = tokio::spawn(run.run());
        SyncHandle::new(status, task)
    }
}
