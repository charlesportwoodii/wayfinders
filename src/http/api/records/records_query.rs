use serde::Deserialize;

use super::RecordFilter;
use crate::http::api::Paging;

/// The query string of a record list: paging plus filters.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RecordsQuery {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub name: Option<String>,
    pub content: Option<String>,
}

impl RecordsQuery {
    pub fn paging(&self) -> Paging {
        Paging {
            page: self.page,
            per_page: self.per_page,
        }
    }

    pub fn filter(&self) -> RecordFilter {
        RecordFilter {
            kind: self.kind.clone(),
            name: self.name.clone(),
            content: self.content.clone(),
        }
    }
}
