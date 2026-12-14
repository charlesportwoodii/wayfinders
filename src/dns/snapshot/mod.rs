use std::collections::BTreeMap;
use std::sync::Arc;

use arc_swap::ArcSwap;
use hickory_proto::rr::Name;

use crate::config::SharedConfig;
use crate::overrides::Overrides;
use crate::zone::Zone;

/// Everything the engine reads to answer a query. Swapped as one unit.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub overrides: Overrides,
    pub zones: BTreeMap<Name, Zone>,
    pub shared: SharedConfig,
}

pub type SharedSnapshot = Arc<ArcSwap<Snapshot>>;
