use serde::Deserialize;

use super::SoaPatch;

/// The body of `POST /zones`. `soa.mname` and `soa.rname` are required; other SOA fields
/// take the UI's defaults.
#[derive(Debug, Clone, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CreateZoneBody {
    pub name: String,
    pub soa: SoaPatch,
}
