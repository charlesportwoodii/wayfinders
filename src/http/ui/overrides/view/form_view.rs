use super::Row;
use crate::overrides::OverrideEntry;

#[derive(Clone, Default)]
pub struct FormView {
    pub editing: Option<usize>,
    pub host: String,
    pub ip: String,
    pub note: String,
}

impl FormView {
    /// The form filled with the entry at `idx`, ready to edit.
    pub fn editing(idx: usize, e: &OverrideEntry) -> FormView {
        FormView {
            editing: Some(idx),
            host: Row::names_text(e),
            ip: e.ip.to_string(),
            note: e.note.clone().unwrap_or_default(),
        }
    }
}
