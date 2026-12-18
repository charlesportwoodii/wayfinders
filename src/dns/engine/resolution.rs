use hickory_proto::op::ResponseCode;
use hickory_proto::rr::{Name, Record};

use super::Step;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub rcode: ResponseCode,
    pub answers: Vec<Record>,
    pub authority: Vec<Record>,
    pub authoritative: bool,
    /// Where the last part of the answer came from (after any CNAME chase).
    pub step: Step,
    /// The local zone that gave the last part of the answer, if one did.
    pub zone: Option<Name>,
}

impl Resolution {
    pub(super) fn servfail(step: Step) -> Self {
        Self {
            rcode: ResponseCode::ServFail,
            answers: Vec::new(),
            authority: Vec::new(),
            authoritative: false,
            step,
            zone: None,
        }
    }
}
