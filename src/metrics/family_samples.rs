use serde::{Deserialize, Serialize};

use super::Sample;

/// Every series of one family. `name` is the short name, without `wayfinder_`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FamilySamples {
    pub name: String,
    pub samples: Vec<Sample>,
}
