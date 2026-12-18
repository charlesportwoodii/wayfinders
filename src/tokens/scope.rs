use hickory_proto::rr::Name;

use super::Access;
use crate::validate::Validator;

/// One grant on an API token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Overrides(Access),
    Zones(Access),
    /// The name is lowercase and absolute.
    Zone(Access, Name),
}

impl Scope {
    /// `overrides:<access>`, `zones:<access>` or `zones:<access>:<zone>`.
    pub fn parse(text: &str) -> Option<Scope> {
        let mut parts = text.splitn(3, ':');
        let target = parts.next()?;
        let access = Access::parse(parts.next()?)?;
        match (target, parts.next()) {
            ("overrides", None) => Some(Scope::Overrides(access)),
            ("zones", None) => Some(Scope::Zones(access)),
            ("zones", Some(zone)) => Self::zone_name(zone).map(|n| Scope::Zone(access, n)),
            _ => None,
        }
    }

    pub fn to_text(&self) -> String {
        match self {
            Scope::Overrides(a) => format!("overrides:{}", a.as_str()),
            Scope::Zones(a) => format!("zones:{}", a.as_str()),
            Scope::Zone(a, n) => format!(
                "zones:{}:{}",
                a.as_str(),
                n.to_ascii().trim_end_matches('.')
            ),
        }
    }

    /// Lowercase absolute form of a zone name, the key every zone comparison uses.
    pub fn zone_key(name: &Name) -> Name {
        let mut n = name.to_lowercase();
        n.set_fqdn(true);
        n
    }

    fn zone_name(text: &str) -> Option<Name> {
        let bare = text.trim_end_matches('.');
        if bare.is_empty() || !Validator::is_hostname(bare) {
            return None;
        }
        Name::from_ascii(bare).ok().map(|n| Self::zone_key(&n))
    }
}
