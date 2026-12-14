//! Turn a KV listing into the next snapshot. Pure: no I/O, the clock is a parameter.

mod applier;
mod apply_outcome;
mod problem;
mod problem_kind;
mod seen;

pub use applier::{Applier, FLAG_CONFIRM_BULK, FLAG_INTENTIONAL_EMPTY};
pub use apply_outcome::ApplyOutcome;
pub use problem::Problem;
pub use problem_kind::ProblemKind;
pub use seen::{Seen, SeenMap};
