use std::net::SocketAddr;
use std::sync::Arc;

use super::Auth;
use crate::config::ListenerKind;
use crate::dns::{SharedSnapshot, UpstreamPools};
use crate::store::{SyncHandle, Writer};

pub struct AppState {
    pub writer: Arc<Writer>,
    pub snapshot: SharedSnapshot,
    pub sync: Arc<SyncHandle>,
    pub pools: Arc<UpstreamPools>,
    pub auth: Arc<Auth>,
    pub node_name: String,
    /// The listeners this node runs, with their bound addresses, for the Status page.
    pub listeners: Vec<(ListenerKind, SocketAddr)>,
}

/// What the handlers share. The state sits behind an `Arc`.
pub type Shared = Arc<AppState>;
