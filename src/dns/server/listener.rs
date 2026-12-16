use std::net::SocketAddr;

use hickory_server::Server;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::end_guard::EndGuard;
use super::handler::Handler;
use super::stream::StreamListener;
use crate::config::ListenerKind;

/// One running listener: its shutdown switch and the task that waits for it to end.
pub(super) struct Listener {
    pub(super) cancel: CancellationToken,
    pub(super) task: JoinHandle<()>,
}

impl Listener {
    pub(super) fn new(cancel: CancellationToken, task: JoinHandle<()>) -> Listener {
        Listener { cancel, task }
    }

    /// Wait for one listener to end. Ending without a shutdown request means the transport is dead.
    pub(super) async fn supervise(
        mut server: Server<Handler>,
        kind: ListenerKind,
        addr: SocketAddr,
        cancel: CancellationToken,
        tx: UnboundedSender<String>,
    ) {
        let _guard = EndGuard::new(
            tx,
            Some(cancel.clone()),
            format!("DNS listener {kind:?} on {addr} stopped"),
        );
        let result = server.block_until_done().await;
        if cancel.is_cancelled() {
            if let Err(error) = result {
                curia::warn!("DNS listener ended with an error", {
                    "error": error.to_string(),
                    "kind": format!("{kind:?}"),
                    "addr": addr.to_string()
                });
            }
        } else {
            curia::error!("DNS listener stopped unexpectedly", {
                "result": format!("{result:?}"),
                "kind": format!("{kind:?}"),
                "addr": addr.to_string()
            });
        }
    }

    /// Like `supervise`, for a DoT or TCP listener on our own accept loop.
    pub(super) async fn supervise_stream(
        stream: StreamListener,
        kind: ListenerKind,
        addr: SocketAddr,
        cancel: CancellationToken,
        tx: UnboundedSender<String>,
    ) {
        let _guard = EndGuard::new(
            tx,
            Some(cancel.clone()),
            format!("DNS listener {kind:?} on {addr} stopped"),
        );
        stream.run().await;
        if !cancel.is_cancelled() {
            curia::error!("DNS listener stopped unexpectedly", {
                "kind": format!("{kind:?}"),
                "addr": addr.to_string()
            });
        }
    }
}
