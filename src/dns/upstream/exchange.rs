use std::io;
use std::time::Duration;

use hickory_proto::op::{Message, Query};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UdpSocket;
use tokio::time::{MissedTickBehavior, interval};

use crate::config::Upstream;

/// The wire exchange with one upstream: a datagram or a length-prefixed stream.
pub(in crate::dns::upstream) struct UpstreamExchange;

impl UpstreamExchange {
    /// A UDP query with no reply is sent again after this long.
    pub(super) const UDP_RESEND: Duration = Duration::from_millis(400);

    /// Same ID and the same single question (name compared ignoring case and the final dot).
    pub(in crate::dns::upstream) fn is_reply_to(m: &Message, id: u16, q: &Query) -> bool {
        m.metadata.id == id
            && m.queries.len() == 1
            && m.queries[0].query_type() == q.query_type()
            && m.queries[0].query_class() == q.query_class()
            && {
                let (a, b) = (m.queries[0].name(), q.name());
                a.zone_of(b) && b.zone_of(a)
            }
    }

    fn parse(buf: &[u8]) -> io::Result<Message> {
        Message::from_vec(buf)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))
    }

    pub(super) async fn udp(
        up: &Upstream,
        bytes: &[u8],
        id: u16,
        q: &Query,
    ) -> io::Result<Message> {
        let bind = if up.addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let sock = UdpSocket::bind(bind).await?;
        sock.connect(up.addr).await?;
        let mut resend = interval(Self::UDP_RESEND);
        resend.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut buf = vec![0u8; 4096];
        loop {
            tokio::select! {
                _ = resend.tick() => {
                    sock.send(bytes).await?;
                }
                got = sock.recv(&mut buf) => {
                    let n = got?;
                    // Ignore stray or malformed datagrams; the timeout ends the wait.
                    if let Ok(m) = Self::parse(&buf[..n])
                        && Self::is_reply_to(&m, id, q)
                    {
                        return Ok(m);
                    }
                }
            }
        }
    }

    /// DNS over a byte stream (TCP or TLS): two-byte length prefix.
    pub(super) async fn stream<S>(mut s: S, bytes: &[u8], id: u16, q: &Query) -> io::Result<Message>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let len = u16::try_from(bytes.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "query too long"))?;
        s.write_u16(len).await?;
        s.write_all(bytes).await?;
        s.flush().await?;
        loop {
            let len = s.read_u16().await?;
            let mut buf = vec![0u8; len as usize];
            s.read_exact(&mut buf).await?;
            let m = Self::parse(&buf)?;
            if Self::is_reply_to(&m, id, q) {
                return Ok(m);
            }
        }
    }
}
