use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct RawEntry {
    pub(super) key: String,
    pub(super) value: Option<String>,
    #[serde(default)]
    pub(super) flags: u64,
    pub(super) modify_index: u64,
}
