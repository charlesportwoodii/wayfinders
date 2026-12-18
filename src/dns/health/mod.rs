//! Health probe: every interval, ask each upstream a test question. An upstream that
//! answers (any response code) is healthy; one that fails to answer leaves rotation.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;

use hickory_proto::op::Query;
use hickory_proto::rr::{Name, RecordType};
use tokio::task::JoinSet;
use tokio::time::{MissedTickBehavior, interval};

use crate::dns::UpstreamPools;

pub(crate) struct HealthProber;

impl HealthProber {
    pub(crate) async fn run(pools: Weak<UpstreamPools>, every: Duration) {
        let mut ticker = interval(every);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            // Hold the pools only while probing, so dropping the last owner ends this task.
            let Some(pools) = pools.upgrade() else { return };
            Self::probe_all(&pools).await;
        }
    }

    async fn probe_all(pools: &Arc<UpstreamPools>) {
        let query = Query::query(Name::root(), RecordType::NS);
        let mut set = JoinSet::new();
        for member in pools.state().all.iter().cloned() {
            let pools = pools.clone();
            let query = query.clone();
            set.spawn(async move {
                let ok = pools.exchange(&member, &query).await.is_ok();
                member.healthy.store(ok, Ordering::Relaxed);
                pools.metrics().upstream_healthy(&member.addr_text, ok);
            });
        }
        while set.join_next().await.is_some() {}
    }
}
