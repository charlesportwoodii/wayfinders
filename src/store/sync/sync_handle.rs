use std::sync::{Arc, Mutex};

use tokio::task::JoinHandle;

use super::SyncStatus;

pub struct SyncHandle {
    status: Arc<Mutex<SyncStatus>>,
    task: JoinHandle<()>,
}

impl SyncHandle {
    pub(super) fn new(status: Arc<Mutex<SyncStatus>>, task: JoinHandle<()>) -> SyncHandle {
        SyncHandle { status, task }
    }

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
