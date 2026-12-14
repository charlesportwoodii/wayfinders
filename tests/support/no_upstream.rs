use async_trait::async_trait;
use hickory_proto::op::Query;
use wayfinder::dns::{ForwardError, Forwarded, Forwarder, PoolId};

/// Upstreams are not the subject here; every forwarded query fails.
pub struct NoUpstream;

#[async_trait]
impl Forwarder for NoUpstream {
    async fn forward(&self, _: &PoolId, _: &Query) -> Result<Forwarded, ForwardError> {
        Err(ForwardError::Failed("no upstream in this test".into()))
    }
}
