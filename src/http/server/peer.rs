use std::net::SocketAddr;

use axum::extract::connect_info::Connected;

/// The peer of one accepted connection, as `Connected` wants it.
pub(crate) struct Peer(pub SocketAddr);

impl Connected<Peer> for SocketAddr {
    fn connect_info(target: Peer) -> Self {
        target.0
    }
}
