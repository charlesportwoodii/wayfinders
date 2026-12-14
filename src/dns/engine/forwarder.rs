use async_trait::async_trait;
use hickory_proto::op::Query;

use super::{Forwarded, PoolId};
use crate::errors::ForwardError;

#[async_trait]
pub trait Forwarder: Send + Sync {
    async fn forward(&self, pool: &PoolId, query: &Query) -> Result<Forwarded, ForwardError>;
}
