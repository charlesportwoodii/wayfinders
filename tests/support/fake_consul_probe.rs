use super::fake_consul::FakeConsul;

/// Test-only controls of the fake: token checks and a simulated restart.
impl FakeConsul {
    /// Like `start`, but every call needs `X-Consul-Token: <token>`: kv calls get 403, txn gets 409
    /// with a permission-denied error (as Consul does with ACLs on).
    pub async fn start_requiring_token(token: &str) -> FakeConsul {
        Self::start_with(Some(token.to_owned())).await
    }

    /// Keep the data, lower the index, and wake blocked waiters (as a Consul restart would).
    pub fn restart_with_lower_index(&self) {
        let mut inner = self.shared.inner.lock().unwrap();
        let lowered = (inner.index / 2).max(1);
        inner.index = lowered;
        for e in inner.data.values_mut() {
            e.modify_index = e.modify_index.min(lowered);
        }
        self.shared.tx.send_modify(|v| *v = (lowered, v.1 + 1));
    }

    /// End every session now, as a TTL expiry would, and release its locks.
    pub fn expire_sessions(&self) {
        let mut inner = self.shared.inner.lock().unwrap();
        if inner.end_sessions(|_, _| true) {
            inner.index += 1;
            let idx = inner.index;
            self.shared.tx.send_modify(|v| v.0 = idx);
        }
    }

    /// The value stored at exactly `key`.
    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let inner = self.shared.inner.lock().unwrap();
        inner.data.get(key).map(|e| e.value.clone())
    }

    /// Write `key` just before the next lock acquire is handled, as if another node wrote it then.
    pub fn write_before_next_acquire(&self, key: &str, value: &[u8]) {
        self.shared.inner.lock().unwrap().before_acquire = Some((key.to_owned(), value.to_vec()));
    }

    /// How many sessions were created so far.
    pub fn session_creates(&self) -> u64 {
        self.shared.inner.lock().unwrap().session_creates
    }

    /// The `X-Consul-Token` value of every request so far, in order (`None` when absent).
    pub fn tokens_seen(&self) -> Vec<Option<String>> {
        self.shared.inner.lock().unwrap().tokens.clone()
    }
}
