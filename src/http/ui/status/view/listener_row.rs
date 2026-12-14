use std::net::SocketAddr;

use crate::config::ListenerKind;

pub struct ListenerRow {
    pub name: &'static str,
    pub addr: String,
}

impl ListenerRow {
    pub fn of(kind: ListenerKind, addr: SocketAddr) -> ListenerRow {
        ListenerRow {
            name: Self::name_of(kind),
            addr: addr.to_string(),
        }
    }

    fn name_of(kind: ListenerKind) -> &'static str {
        match kind {
            ListenerKind::Udp => "DNS over UDP",
            ListenerKind::Tcp => "DNS over TCP",
            ListenerKind::Dot => "DNS over TLS",
            ListenerKind::Doq => "DNS over QUIC",
            ListenerKind::DohH3 => "DNS over HTTPS (HTTP/3)",
            ListenerKind::Https => "DNS over HTTPS and web UI",
        }
    }
}
