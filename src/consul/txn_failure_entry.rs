use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct TxnFailureEntry {
    pub(super) what: String,
}
