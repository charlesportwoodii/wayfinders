use std::net::Ipv4Addr;
use std::time::Duration;

use async_trait::async_trait;
use hickory_proto::op::{Query, ResponseCode};
use hickory_proto::rr::rdata::A;
use hickory_proto::rr::{Name, RData, Record};
use wayfinder::dns::{ForwardError, Forwarded, Forwarder, PoolId};

/// Names under `slow.example.test.` answer A 192.0.2.50 after one second; every other name
/// answers A 192.0.2.51 at once.
pub struct SlowForwarder;

#[async_trait]
impl Forwarder for SlowForwarder {
    async fn forward(&self, _: &PoolId, query: &Query) -> Result<Forwarded, ForwardError> {
        let slow = Name::from_ascii("slow.example.test.").unwrap();
        let ip = if slow.zone_of(query.name()) {
            tokio::time::sleep(Duration::from_secs(1)).await;
            Ipv4Addr::new(192, 0, 2, 50)
        } else {
            Ipv4Addr::new(192, 0, 2, 51)
        };
        Ok(Forwarded {
            rcode: ResponseCode::NoError,
            answers: vec![Record::from_rdata(
                query.name().clone(),
                60,
                RData::A(A(ip)),
            )],
            authority: Vec::new(),
        })
    }
}
