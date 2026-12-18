use hickory_proto::op::ResponseCode;

/// A DNS response code, with the rare ones folded into `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RcodeLabel {
    NoError,
    FormErr,
    ServFail,
    NxDomain,
    NotImp,
    Refused,
    Other,
}

impl RcodeLabel {
    /// The label name this value goes under.
    pub const LABEL: &'static str = "rcode";
    pub const COUNT: usize = 7;
    pub const ALL: [RcodeLabel; 7] = [
        RcodeLabel::NoError,
        RcodeLabel::FormErr,
        RcodeLabel::ServFail,
        RcodeLabel::NxDomain,
        RcodeLabel::NotImp,
        RcodeLabel::Refused,
        RcodeLabel::Other,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn as_str(self) -> &'static str {
        match self {
            RcodeLabel::NoError => "NOERROR",
            RcodeLabel::FormErr => "FORMERR",
            RcodeLabel::ServFail => "SERVFAIL",
            RcodeLabel::NxDomain => "NXDOMAIN",
            RcodeLabel::NotImp => "NOTIMP",
            RcodeLabel::Refused => "REFUSED",
            RcodeLabel::Other => "OTHER",
        }
    }

    pub fn of(code: ResponseCode) -> RcodeLabel {
        match code {
            ResponseCode::NoError => RcodeLabel::NoError,
            ResponseCode::FormErr => RcodeLabel::FormErr,
            ResponseCode::ServFail => RcodeLabel::ServFail,
            ResponseCode::NXDomain => RcodeLabel::NxDomain,
            ResponseCode::NotImp => RcodeLabel::NotImp,
            ResponseCode::Refused => RcodeLabel::Refused,
            _ => RcodeLabel::Other,
        }
    }
}
