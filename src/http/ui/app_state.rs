use std::net::SocketAddr;
use std::sync::Arc;

use super::Auth;
use crate::acme::AcmeStatus;
use crate::config::ListenerKind;
use crate::dns::{SharedSnapshot, UpstreamPools};
use crate::metrics::ClusterView;
use crate::store::{SyncHandle, Writer};
use crate::tls::CertStore;
use crate::tokens::{TokenStore, TokenWriter};

pub struct AppState {
    pub writer: Arc<Writer>,
    pub snapshot: SharedSnapshot,
    pub sync: Arc<SyncHandle>,
    pub pools: Arc<UpstreamPools>,
    pub auth: Arc<Auth>,
    pub tokens: Arc<TokenStore>,
    pub token_writer: Arc<TokenWriter>,
    pub node_name: String,
    /// The listeners this node runs, with their bound addresses, for the Status page.
    pub listeners: Vec<(ListenerKind, SocketAddr)>,
    /// The certificate this node serves.
    pub certs: Arc<CertStore>,
    /// This node's renewal checks; `None` when it has no `acme` block.
    pub acme: Option<Arc<AcmeStatus>>,
    /// Heartbeats of every node, for the token page's last-used column.
    pub cluster: Arc<ClusterView>,
}

/// What the handlers share. The state sits behind an `Arc`.
pub type Shared = Arc<AppState>;
