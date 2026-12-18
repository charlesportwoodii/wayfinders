use serde::Serialize;

use crate::http::api::records::RecordMapper;
use crate::zone::SoaFields;

/// The SOA fields of a zone object. `ttl` is the zone's default TTL (`$TTL`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct SoaBody {
    pub mname: String,
    pub rname: String,
    pub serial: u32,
    pub refresh: u32,
    pub retry: u32,
    pub expire: u32,
    pub minimum: u32,
    pub ttl: u32,
}

impl SoaBody {
    pub fn of(s: &SoaFields) -> SoaBody {
        SoaBody {
            mname: RecordMapper::name_text(&s.mname),
            rname: RecordMapper::name_text(&s.rname),
            serial: s.serial,
            refresh: s.refresh,
            retry: s.retry,
            expire: s.expire,
            minimum: s.minimum,
            ttl: s.ttl,
        }
    }
}
