use hickory_proto::op::ResponseCode;
use hickory_proto::rr::Record;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forwarded {
    pub rcode: ResponseCode,
    pub answers: Vec<Record>,
    pub authority: Vec<Record>,
}
