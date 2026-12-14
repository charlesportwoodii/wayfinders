use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct RestoreForm {
    pub at: u64,
    /// ModifyIndex of the live key when the diff page was rendered.
    pub index: u64,
}
