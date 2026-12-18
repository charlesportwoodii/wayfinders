use serde::Serialize;

use super::SoaBody;
use crate::http::api::records::RecordMapper;
use crate::zone::Zone;

/// A zone object. Its `id` is its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ZoneBody {
    pub id: String,
    pub name: String,
    /// `null` when the zone was read from the local copy because Consul is down.
    pub modify_index: Option<u64>,
    pub record_count: usize,
    pub soa: SoaBody,
}

impl ZoneBody {
    pub fn of(z: &Zone, modify_index: Option<u64>) -> ZoneBody {
        let name = RecordMapper::name_text(&z.origin);
        ZoneBody {
            id: name.clone(),
            name,
            modify_index,
            record_count: z.record_count(),
            soa: SoaBody::of(&z.soa),
        }
    }
}
