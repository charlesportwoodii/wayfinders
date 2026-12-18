use serde::Deserialize;

/// `?confirm_bulk=true` (zones) and `?confirm_empty=true` (overrides) of a single-record write.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct ConfirmQuery {
    pub confirm_bulk: bool,
    pub confirm_empty: bool,
}
