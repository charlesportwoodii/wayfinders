use std::sync::Arc;

use crate::metrics::MetricsRegistry;
use crate::metrics::labels::ListenerLabel;

/// One open stream connection on the gauge, taken off when the guard drops, however the
/// connection ends.
pub(super) struct StreamGauge {
    metrics: Arc<MetricsRegistry>,
    listener: ListenerLabel,
}

impl StreamGauge {
    /// Counts one more open connection until the guard is dropped.
    pub(super) fn new(metrics: Arc<MetricsRegistry>, listener: ListenerLabel) -> StreamGauge {
        metrics.stream_conns(listener, 1);
        StreamGauge { metrics, listener }
    }
}

impl Drop for StreamGauge {
    fn drop(&mut self) {
        self.metrics.stream_conns(self.listener, -1);
    }
}
