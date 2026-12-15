//! Minimal Consul KV client. Uses `/v1/kv` (with `?acquire=` / `?release=`), `/v1/txn` and
//! `/v1/session`, against Consul 2.x.

mod client;
mod kv_entry;
mod kv_list;
mod raw_entry;
mod session_request;
mod txn_failure;
mod txn_failure_entry;
mod txn_op;

pub use client::Client;
pub use kv_entry::KvEntry;
pub use kv_list::KvList;
pub use session_request::SessionRequest;
pub use txn_op::TxnOp;
