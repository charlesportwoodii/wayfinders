//! `wayfinder compare`: ask two DNS servers the same questions and report where they differ.
//!
//! Used at cutover, with the old server on one address and wayfinder on the other. Answers are
//! compared as sorted record sets; TTLs and header flags are ignored.

mod comparer;
mod diff;
mod failure;
mod name_list;
mod report;

pub use comparer::Comparer;
pub use diff::Diff;
pub use failure::Failure;
pub use name_list::NameList;
pub use report::Report;
