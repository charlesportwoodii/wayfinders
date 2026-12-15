use std::sync::Arc;

use super::run::Run;
use super::{SyncHandle, SyncOptions};
use crate::consul::Client;
use crate::dns::{SharedSnapshot, Snapshot};
use crate::store::LocalCopy;

pub type OnChange = Arc<dyn Fn(&Snapshot) + Send + Sync>;
/// Called with the cert and key PEM from KV each time either key changes and both exist.
pub type OnTls = Arc<dyn Fn(&[u8], &[u8]) + Send + Sync>;

pub struct Syncer;

impl Syncer {
    pub fn spawn(
        client: Client,
        prefix: String,
        node_name: String,
        local: LocalCopy,
        snapshot: SharedSnapshot,
        on_change: OnChange,
        on_tls: OnTls,
    ) -> SyncHandle {
        Self::spawn_with(
            client,
            prefix,
            node_name,
            local,
            snapshot,
            on_change,
            on_tls,
            SyncOptions::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with(
        client: Client,
        prefix: String,
        node_name: String,
        local: LocalCopy,
        snapshot: SharedSnapshot,
        on_change: OnChange,
        on_tls: OnTls,
        opts: SyncOptions,
    ) -> SyncHandle {
        let run = Run::new(
            client, prefix, node_name, local, snapshot, on_change, on_tls, opts,
        );
        let status = run.status();
        let task = tokio::spawn(run.run());
        SyncHandle::new(status, task)
    }
}
