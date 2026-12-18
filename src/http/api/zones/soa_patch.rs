use hickory_proto::rr::Name;
use serde::{Deserialize, Serialize};

use crate::errors::ApiError;
use crate::http::ui::NameInput;
use crate::zone::SoaFields;

/// SOA fields in a request: only those given change. The serial is never set here; the
/// writer moves it on every save.
#[derive(Debug, Clone, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SoaPatch {
    pub mname: Option<String>,
    pub rname: Option<String>,
    pub refresh: Option<u32>,
    pub retry: Option<u32>,
    pub expire: Option<u32>,
    pub minimum: Option<u32>,
    pub ttl: Option<u32>,
}

impl SoaPatch {
    /// `base` with the given fields changed. `at` is the JSON Pointer of the SOA object.
    pub fn apply(&self, base: &SoaFields, origin: &Name, at: &str) -> Result<SoaFields, ApiError> {
        let name = |v: &Option<String>, current: &Name, field: &str| match v {
            None => Ok(current.clone()),
            Some(s) => NameInput::target(s, origin)
                .map_err(|e| ApiError::invalid(format!("{at}/{field}"), e.to_string())),
        };
        Ok(SoaFields {
            mname: name(&self.mname, &base.mname, "mname")?,
            rname: name(&self.rname, &base.rname, "rname")?,
            serial: base.serial,
            refresh: self.refresh.unwrap_or(base.refresh),
            retry: self.retry.unwrap_or(base.retry),
            expire: self.expire.unwrap_or(base.expire),
            minimum: self.minimum.unwrap_or(base.minimum),
            ttl: self.ttl.unwrap_or(base.ttl),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.mname.is_none()
            && self.rname.is_none()
            && self.refresh.is_none()
            && self.retry.is_none()
            && self.expire.is_none()
            && self.minimum.is_none()
            && self.ttl.is_none()
    }
}
