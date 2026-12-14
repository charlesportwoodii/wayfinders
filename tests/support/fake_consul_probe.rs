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

    /// The `X-Consul-Token` value of every request so far, in order (`None` when absent).
    pub fn tokens_seen(&self) -> Vec<Option<String>> {
        self.shared.inner.lock().unwrap().tokens.clone()
    }
}
