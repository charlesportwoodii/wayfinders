use super::{Problem, SeenMap};
use crate::dns::Snapshot;

#[derive(Debug)]
pub struct ApplyOutcome {
    pub snapshot: Snapshot,
    pub problems: Vec<Problem>,
    pub changed: bool,
    /// The last KV value seen per zone, to carry into the next `apply_seen` call.
    pub seen: SeenMap,
}
