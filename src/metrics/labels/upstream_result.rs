/// The outcome of one query to an upstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamResult {
    Ok,
    Error,
    Timeout,
    ServFail,
    Refused,
}

impl UpstreamResult {
    /// The label name this value goes under.
    pub const LABEL: &'static str = "result";
    pub const COUNT: usize = 5;
    pub const ALL: [UpstreamResult; 5] = [
        UpstreamResult::Ok,
        UpstreamResult::Error,
        UpstreamResult::Timeout,
        UpstreamResult::ServFail,
        UpstreamResult::Refused,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn as_str(self) -> &'static str {
        match self {
            UpstreamResult::Ok => "ok",
            UpstreamResult::Error => "error",
            UpstreamResult::Timeout => "timeout",
            UpstreamResult::ServFail => "servfail",
            UpstreamResult::Refused => "refused",
        }
    }
}
