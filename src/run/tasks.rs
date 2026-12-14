use std::sync::Arc;

use tokio::task::JoinHandle;

use crate::dns::EndGuard;
use crate::http::HttpServer;
use crate::store::SyncHandle;

/// Background tasks and the syncer; dropping the guard stops them all. The syncer belongs
/// here, not to the web app, so it runs for as long as the node does.
pub(super) struct Tasks {
    pub(super) tasks: Vec<JoinHandle<()>>,
    pub(super) https: Vec<JoinHandle<()>>,
    pub(super) sync: Option<Arc<SyncHandle>>,
}

impl Tasks {
    pub(super) fn new() -> Tasks {
        Tasks {
            tasks: Vec::new(),
            https: Vec::new(),
            sync: None,
        }
    }

    /// Logs at error level if the HTTPS accept task ends. Dropping this task stops the server.
    pub(super) async fn watch_http(mut server: HttpServer, _guard: EndGuard) {
        let result = server.ended().await;
        curia::error!("HTTPS server stopped unexpectedly", {
            "addr": server.local_addr().to_string(),
            "result": format!("{result:?}")
        });
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        for t in self.tasks.iter().chain(&self.https) {
            t.abort();
        }
        if let Some(sync) = &self.sync {
            sync.stop();
        }
    }
}
