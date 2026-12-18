use std::sync::{Arc, Mutex};

use tokio::task::JoinHandle;

use super::{OnHeartbeat, SyncStatus};

pub struct SyncHandle {
    status: Arc<Mutex<SyncStatus>>,
    heartbeat: Arc<Mutex<Option<OnHeartbeat>>>,
    task: JoinHandle<()>,
}

impl SyncHandle {
    pub(super) fn new(
        status: Arc<Mutex<SyncStatus>>,
        heartbeat: Arc<Mutex<Option<OnHeartbeat>>>,
        task: JoinHandle<()>,
    ) -> SyncHandle {
        SyncHandle {
            status,
            heartbeat,
            task,
        }
    }

    /// Adds the fields `f` returns to every heartbeat from now on.
    pub fn set_heartbeat(&self, f: OnHeartbeat) {
        *self.heartbeat.lock().unwrap() = Some(f);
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
