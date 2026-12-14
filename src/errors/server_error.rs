use std::io;
use std::net::SocketAddr;

use crate::config::ListenerKind;

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("cannot listen on {addr} ({kind:?}): {source}")]
    Bind {
        kind: ListenerKind,
        addr: SocketAddr,
        source: io::Error,
    },
    #[error("cannot start {kind:?} listener on {addr}: {message}")]
    Register {
        kind: ListenerKind,
        addr: SocketAddr,
        message: String,
    },
}
