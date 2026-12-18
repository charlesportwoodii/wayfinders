use serde::Deserialize;

use super::SoaPatch;

/// The body of `PATCH /zones/{zone_id}`: only the SOA can change.
#[derive(Debug, Clone, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ZonePatch {
    pub soa: SoaPatch,
}
