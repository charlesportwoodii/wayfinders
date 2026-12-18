use crate::tokens::{Scope, StoredToken};

/// One token in the table.
pub struct Row {
    pub id: String,
    pub name: String,
    pub scopes: Vec<String>,
    pub last_used: String,
}

impl Row {
    /// The row for `id`, with its last use given in Unix milliseconds.
    pub fn of(id: String, t: &StoredToken, last_used: Option<u64>, now_ms: u64) -> Row {
        Row {
            id,
            name: t.name.clone(),
            scopes: t
                .scopes
                .iter()
                .map(|s| Scope::parse(s).map_or_else(|| s.clone(), |p| p.to_text()))
                .collect(),
            last_used: last_used.map_or_else(|| "never".into(), |at| Self::ago(now_ms, at)),
        }
    }

    /// `just now`, `5m ago`, `3h ago` or `2d ago`.
    pub fn ago(now_ms: u64, at_ms: u64) -> String {
        let secs = now_ms.saturating_sub(at_ms) / 1000;
        match secs {
            0..60 => "just now".into(),
            60..3600 => format!("{}m ago", secs / 60),
            3600..86_400 => format!("{}h ago", secs / 3600),
            _ => format!("{}d ago", secs / 86_400),
        }
    }
}
