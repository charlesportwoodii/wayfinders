use std::io;
use std::net::SocketAddr;

use socket2::{Domain, Protocol, SockRef, Socket, Type};
use tokio::net::UdpSocket;

/// Binds a DNS UDP listener socket with a receive buffer large enough for a burst of queries.
pub struct UdpBind;

impl UdpBind {
    /// The receive buffer asked for. The kernel charges each queued datagram for its whole
    /// driver buffer (2-4 KB on a Pi), so the default (about 208 KB on Linux) holds only about
    /// 64 queries.
    pub const RECV_BUFFER: usize = 1 << 20;

    /// Bind `addr` and ask for `RECV_BUFFER`. Logs a warning when the kernel grants less.
    /// Call from inside a tokio runtime.
    pub fn open(addr: SocketAddr) -> io::Result<UdpSocket> {
        let sock = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
        if let Err(e) = sock.set_recv_buffer_size(Self::RECV_BUFFER) {
            curia::warn!("udp receive buffer not set", {
                "addr": addr.to_string(),
                "error": e.to_string(),
            });
        }
        sock.bind(&addr.into())?;
        sock.set_nonblocking(true)?;
        let sock = UdpSocket::from_std(sock.into())?;
        Self::report(addr, &sock);
        Ok(sock)
    }

    /// The receive buffer the kernel granted, as the kernel reports it. Linux reports twice the
    /// usable size.
    pub fn granted(sock: &UdpSocket) -> io::Result<usize> {
        SockRef::from(sock).recv_buffer_size()
    }

    fn report(addr: SocketAddr, sock: &UdpSocket) {
        let Ok(granted) = Self::granted(sock) else {
            return;
        };
        if granted < Self::RECV_BUFFER {
            curia::warn!("udp receive buffer smaller than asked; raise net.core.rmem_max", {
                "addr": addr.to_string(),
                "requested": Self::RECV_BUFFER,
                "granted": granted,
            });
        }
    }
}
