//! The local copy of the applied data on disk.

mod local_copy;
mod tls_copy;

pub use local_copy::LocalCopy;
pub use tls_copy::{PemPair, TlsCopy};
