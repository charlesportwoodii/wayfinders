use bytes::{Buf, BytesMut};

/// DNS over a byte stream (RFC 1035 4.2.2): each message has a two-byte length before it.
pub(crate) struct Frame;

impl Frame {
    /// Take one whole message out of `buf`, or `None` until enough bytes have arrived.
    pub(crate) fn take(buf: &mut BytesMut) -> Option<Vec<u8>> {
        if buf.len() < 2 {
            return None;
        }
        let len = usize::from(u16::from_be_bytes([buf[0], buf[1]]));
        if buf.len() < 2 + len {
            return None;
        }
        buf.advance(2);
        Some(buf.split_to(len).to_vec())
    }

    /// `msg` with its length in front, or `None` when it is too long for a stream.
    pub(crate) fn wrap(msg: &[u8]) -> Option<Vec<u8>> {
        let len = u16::try_from(msg.len()).ok()?;
        let mut out = Vec::with_capacity(msg.len() + 2);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(msg);
        Some(out)
    }
}
