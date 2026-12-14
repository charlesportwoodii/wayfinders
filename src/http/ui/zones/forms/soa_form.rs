use hickory_proto::rr::Name;
use serde::Deserialize;

use crate::http::ui::NameInput;
use crate::http::ui::zones::Ttl;
use crate::zone::SoaFields;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct SoaForm {
    pub index: u64,
    pub mname: String,
    pub rname: String,
    pub refresh: String,
    pub retry: String,
    pub expire: String,
    pub minimum: String,
    pub ttl: String,
}

impl SoaForm {
    /// The SOA this form asks for. The serial stays as it is; the writer moves it.
    pub fn parse(&self, origin: &Name, serial: u32) -> Result<SoaFields, String> {
        Ok(SoaFields {
            mname: NameInput::target(&self.mname, origin).map_err(|e| e.to_string())?,
            rname: NameInput::target(&self.rname, origin).map_err(|e| e.to_string())?,
            serial,
            refresh: Ttl::parse_secs("Refresh", &self.refresh)?,
            retry: Ttl::parse_secs("Retry", &self.retry)?,
            expire: Ttl::parse_secs("Expire", &self.expire)?,
            minimum: Ttl::parse_secs("Minimum", &self.minimum)?,
            ttl: Ttl::parse_secs("Default TTL", &self.ttl)?,
        })
    }
}
