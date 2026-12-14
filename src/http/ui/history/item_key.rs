use crate::store::Applier;

pub struct ItemKey;

impl ItemKey {
    /// A key this page can show: the overrides, the shared settings or a zone.
    pub fn is_valid(key: &str) -> bool {
        key == "overrides"
            || key == "shared.hcl"
            || key
                .strip_prefix("zones/")
                .is_some_and(|z| !z.ends_with('.') && Applier::is_valid_zone_name(z))
    }

    /// The key as one path segment.
    pub fn encode(key: &str) -> String {
        key.replace('/', "%2F")
    }
}
