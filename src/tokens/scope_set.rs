use hickory_proto::rr::Name;

use super::{Access, Scope};

/// Every grant on one token, with the checks the API makes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeSet {
    scopes: Vec<Scope>,
}

impl ScopeSet {
    pub fn new(scopes: Vec<Scope>) -> ScopeSet {
        ScopeSet { scopes }
    }

    pub fn scopes(&self) -> &[Scope] {
        &self.scopes
    }

    pub fn can_overrides(&self, wanted: Access) -> bool {
        self.scopes
            .iter()
            .any(|s| matches!(s, Scope::Overrides(a) if a.covers(wanted)))
    }

    /// True for a grant on every zone, which creating a zone needs.
    pub fn can_all_zones(&self, wanted: Access) -> bool {
        self.scopes
            .iter()
            .any(|s| matches!(s, Scope::Zones(a) if a.covers(wanted)))
    }

    pub fn can_zone(&self, zone: &Name, wanted: Access) -> bool {
        if self.can_all_zones(wanted) {
            return true;
        }
        let key = Scope::zone_key(zone);
        self.scopes
            .iter()
            .any(|s| matches!(s, Scope::Zone(a, n) if a.covers(wanted) && *n == key))
    }

    /// True when the token holds any grant on zones.
    pub fn any_zones(&self) -> bool {
        self.scopes
            .iter()
            .any(|s| matches!(s, Scope::Zones(_) | Scope::Zone(..)))
    }
}
