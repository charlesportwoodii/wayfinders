use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct DeleteForm {
    pub index: u64,
    pub confirm_bulk: String,
    pub confirm: String,
}
