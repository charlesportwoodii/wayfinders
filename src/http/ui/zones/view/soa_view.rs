use crate::zone::SoaFields;

pub struct SoaView {
    pub mname: String,
    pub rname: String,
    pub serial: u32,
    pub refresh: String,
    pub retry: String,
    pub expire: String,
    pub minimum: String,
    pub ttl: String,
}

impl SoaView {
    pub fn of(s: &SoaFields) -> SoaView {
        SoaView {
            mname: s.mname.to_string(),
            rname: s.rname.to_string(),
            serial: s.serial,
            refresh: s.refresh.to_string(),
            retry: s.retry.to_string(),
            expire: s.expire.to_string(),
            minimum: s.minimum.to_string(),
            ttl: s.ttl.to_string(),
        }
    }
}
