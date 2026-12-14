use serde::Deserialize;

use super::txn_failure_entry::TxnFailureEntry;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct TxnFailure {
    pub(super) errors: Option<Vec<TxnFailureEntry>>,
}
