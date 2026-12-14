//! The only write path to Consul KV. Every save is validated first and is one CAS transaction
//! that also keeps the old value under `history/`. Keys passed in and out are relative to the
//! configured prefix (`zones/example.test`, `overrides`, `shared.hcl`).

mod committed;
mod history_entry;
mod save_outcome;
mod writer;

pub use history_entry::HistoryEntry;
pub use save_outcome::SaveOutcome;
pub use writer::Writer;
