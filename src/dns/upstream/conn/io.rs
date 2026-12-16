use tokio::io::{AsyncRead, AsyncWrite};

/// A byte stream to an upstream (TCP or TLS).
pub(in crate::dns::upstream) trait Io:
    AsyncRead + AsyncWrite + Unpin + Send
{
}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
