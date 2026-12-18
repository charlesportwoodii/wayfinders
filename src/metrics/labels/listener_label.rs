use crate::config::ListenerKind;

/// The DNS listener a query came in on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenerLabel {
    Udp,
    Tcp,
    Dot,
    Doq,
    Doh,
    Doh3,
}

impl ListenerLabel {
    /// The label name this value goes under.
    pub const LABEL: &'static str = "listener";
    pub const COUNT: usize = 6;
    pub const ALL: [ListenerLabel; 6] = [
        ListenerLabel::Udp,
        ListenerLabel::Tcp,
        ListenerLabel::Dot,
        ListenerLabel::Doq,
        ListenerLabel::Doh,
        ListenerLabel::Doh3,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ListenerLabel::Udp => "udp",
            ListenerLabel::Tcp => "tcp",
            ListenerLabel::Dot => "dot",
            ListenerLabel::Doq => "doq",
            ListenerLabel::Doh => "doh",
            ListenerLabel::Doh3 => "doh3",
        }
    }

    /// The label of a listener kind. The HTTPS listener serves DoH.
    pub fn of(kind: ListenerKind) -> ListenerLabel {
        match kind {
            ListenerKind::Udp => ListenerLabel::Udp,
            ListenerKind::Tcp => ListenerLabel::Tcp,
            ListenerKind::Dot => ListenerLabel::Dot,
            ListenerKind::Doq => ListenerLabel::Doq,
            ListenerKind::DohH3 => ListenerLabel::Doh3,
            ListenerKind::Https => ListenerLabel::Doh,
        }
    }
}
