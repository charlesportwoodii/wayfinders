//! Minimal Consul KV client. Uses only `/v1/kv` and `/v1/txn`, which exist in Consul 1.5.

mod client;
mod kv_entry;
mod kv_list;
mod raw_entry;
mod txn_failure;
mod txn_failure_entry;
mod txn_op;

pub use client::Client;
pub use kv_entry::KvEntry;
pub use kv_list::KvList;
pub use txn_op::TxnOp;
