use crate::config::ForwardZone;

pub struct ZoneLabel;

impl ZoneLabel {
    /// The group id of the default upstreams.
    pub const DEFAULT: &'static str = "default";

    /// The zone name without its trailing dot.
    pub fn of(z: &ForwardZone) -> String {
        z.name.to_ascii().trim_end_matches('.').to_string()
    }
}
