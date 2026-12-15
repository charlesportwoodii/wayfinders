use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;

use super::KvEntry;
use crate::errors::ConsulError;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct RawEntry {
    pub(super) key: String,
    pub(super) value: Option<String>,
    #[serde(default)]
    pub(super) flags: u64,
    pub(super) modify_index: u64,
}

impl RawEntry {
    pub(super) fn into_entry(self) -> Result<KvEntry, ConsulError> {
        let value = match self.value {
            Some(v) => STANDARD
                .decode(v)
                .map_err(|e| ConsulError::Bad(e.to_string()))?,
            None => Vec::new(),
        };
        Ok(KvEntry {
            key: self.key,
            value,
            flags: self.flags,
            modify_index: self.modify_index,
        })
    }
}
