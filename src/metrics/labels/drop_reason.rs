/// Why a query or its reply was dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropReason {
    SendFailed,
    EncodeFailed,
    TooLong,
    StreamSlotsFull,
    AcceptFailed,
    FormErr,
    NotImp,
}

impl DropReason {
    /// The label name this value goes under.
    pub const LABEL: &'static str = "reason";
    pub const COUNT: usize = 7;
    pub const ALL: [DropReason; 7] = [
        DropReason::SendFailed,
        DropReason::EncodeFailed,
        DropReason::TooLong,
        DropReason::StreamSlotsFull,
        DropReason::AcceptFailed,
        DropReason::FormErr,
        DropReason::NotImp,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn as_str(self) -> &'static str {
        match self {
            DropReason::SendFailed => "send_failed",
            DropReason::EncodeFailed => "encode_failed",
            DropReason::TooLong => "too_long",
            DropReason::StreamSlotsFull => "stream_slots_full",
            DropReason::AcceptFailed => "accept_failed",
            DropReason::FormErr => "formerr",
            DropReason::NotImp => "notimp",
        }
    }
}
