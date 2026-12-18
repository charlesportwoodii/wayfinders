//! Batches of record changes, and the CAS retry loop that saves them.

mod batch_engine;
mod batch_request;
mod batch_result;
mod record_ref;
mod save_loop;

pub use batch_engine::BatchEngine;
pub use batch_request::BatchRequest;
pub use batch_result::BatchResult;
pub use record_ref::RecordRef;
pub use save_loop::SaveLoop;
