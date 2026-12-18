use std::sync::Arc;

use super::run::Run;
use super::{SyncHandle, SyncOptions};
use crate::consul::Client;
use crate::dns::{SharedSnapshot, Snapshot};
use crate::store::LocalCopy;
use crate::tokens::TokenStore;

pub type OnChange = Arc<dyn Fn(&Snapshot) + Send + Sync>;
/// Called with the cert and key PEM from KV each time either key changes and both exist.
pub type OnTls = Arc<dyn Fn(&[u8], &[u8]) + Send + Sync>;
/// Extra fields for each `nodes/<name>` heartbeat, merged into its JSON object.
pub type OnHeartbeat = Arc<dyn Fn() -> serde_json::Map<String, serde_json::Value> + Send + Sync>;

pub struct Syncer;

impl Syncer {
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        client: Client,
        prefix: String,
        node_name: String,
        local: LocalCopy,
        snapshot: SharedSnapshot,
        on_change: OnChange,
        on_tls: OnTls,
        tokens: Arc<TokenStore>,
    ) -> SyncHandle {
        Self::spawn_with(
            client,
            prefix,
            node_name,
            local,
            snapshot,
            on_change,
            on_tls,
            tokens,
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
        tokens: Arc<TokenStore>,
        opts: SyncOptions,
    ) -> SyncHandle {
        let run = Run::new(
            client, prefix, node_name, local, snapshot, on_change, on_tls, tokens, opts,
        );
        let status = run.status();
        let heartbeat = run.heartbeat();
        let task = tokio::spawn(run.run());
        SyncHandle::new(status, heartbeat, task)
    }
}
