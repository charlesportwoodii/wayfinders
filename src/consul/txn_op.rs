use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TxnOp {
    Set {
        key: String,
        value: Vec<u8>,
        flags: u64,
    },
    Cas {
        key: String,
        value: Vec<u8>,
        flags: u64,
        index: u64,
    },
    Delete {
        key: String,
    },
    DeleteCas {
        key: String,
        index: u64,
    },
}

impl TxnOp {
    pub(super) fn to_json(&self) -> serde_json::Value {
        match self {
            TxnOp::Set { key, value, flags } => {
                json!({"KV": {"Verb": "set", "Key": key, "Value": STANDARD.encode(value), "Flags": flags}})
            }
            TxnOp::Cas {
                key,
                value,
                flags,
                index,
            } => json!({"KV": {
                "Verb": "cas", "Key": key, "Value": STANDARD.encode(value), "Flags": flags, "Index": index}}),
            TxnOp::Delete { key } => json!({"KV": {"Verb": "delete", "Key": key}}),
            TxnOp::DeleteCas { key, index } => {
                json!({"KV": {"Verb": "delete-cas", "Key": key, "Index": index}})
            }
        }
    }
}
