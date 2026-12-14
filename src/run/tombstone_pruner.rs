use std::time::Duration;

use crate::store::Writer;

pub struct TombstonePruner;

impl TombstonePruner {
    /// Remove tombstones older than 30 days: first after `first`, then every `every`. Every node
    /// runs this; the first to finish does the work and the rest find nothing. A failure is
    /// logged and the next round tries again.
    #[doc(hidden)]
    pub async fn run(writer: Writer, first: Duration, every: Duration) {
        let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + first, every);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if let Err(e) = writer.prune_tombstones(std::time::SystemTime::now()).await {
                curia::warn!("tombstone pruning failed", { "error": e.to_string() });
            }
        }
    }
}
