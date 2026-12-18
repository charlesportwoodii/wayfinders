use serde::Deserialize;

use crate::http::api::Paging;

/// The query string of the zone list: paging plus `?name=`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ZonesQuery {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
    pub name: Option<String>,
}

impl ZonesQuery {
    pub fn paging(&self) -> Paging {
        Paging {
            page: self.page,
            per_page: self.per_page,
        }
    }
}
