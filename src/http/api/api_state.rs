use std::sync::Arc;

use super::FailLimiter;
use crate::dns::SharedSnapshot;
use crate::metrics::MetricsRegistry;
use crate::store::{SyncHandle, Writer};
use crate::tokens::TokenStore;

/// What every API handler can reach.
pub struct ApiState {
    pub writer: Arc<Writer>,
    pub snapshot: SharedSnapshot,
    pub sync: Arc<SyncHandle>,
    pub tokens: Arc<TokenStore>,
    pub limiter: FailLimiter,
    pub metrics: Arc<MetricsRegistry>,
}

impl ApiState {
    pub fn new_shared(
        writer: Arc<Writer>,
        snapshot: SharedSnapshot,
        sync: Arc<SyncHandle>,
        tokens: Arc<TokenStore>,
        limiter: FailLimiter,
        metrics: Arc<MetricsRegistry>,
    ) -> Arc<ApiState> {
        Arc::new(ApiState {
            writer,
            snapshot,
            sync,
            tokens,
            limiter,
            metrics,
        })
    }
}
