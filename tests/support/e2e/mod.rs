//! Clients and node starters for the whole-process tests.

mod consul;
mod node;
mod transport;
mod ui;

pub use consul::Consul;
pub use node::{Node, dot_leaf, start_acme_node, start_node};
pub use transport::{Transport, ask, wait_all_transports, wait_for};
pub use ui::{Ui, hidden};

pub const USER: &str = "admin";
pub const PASS: &str = "correct horse battery staple";
