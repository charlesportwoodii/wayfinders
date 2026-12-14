use serde::Deserialize;

use crate::overrides::{OverrideEntry, Overrides};

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct SaveForm {
    pub action: String,
    pub index: u64,
    pub row: usize,
    pub host: String,
    pub ip: String,
    pub note: String,
    pub confirm: String,
}

impl SaveForm {
    /// One entry from the form fields, checked by the same parser that reads the stored text.
    pub fn entry(&self) -> Result<OverrideEntry, String> {
        let (host, ip) = (self.host.trim(), self.ip.trim());
        if host.is_empty() {
            return Err("Enter a hostname".into());
        }
        if host.contains('#') || ip.contains(char::is_whitespace) {
            return Err("The hostname or address has a character that is not allowed".into());
        }
        let note = self.note.trim().replace(['\r', '\n'], " ");
        let mut line = format!("{ip} {host}");
        if !note.is_empty() {
            line.push_str(&format!(" # {note}"));
        }
        let parsed = Overrides::parse(&line).map_err(|e| {
            let m = e.to_string();
            m.strip_prefix("line 1: ").unwrap_or(&m).to_string()
        })?;
        parsed
            .entries
            .into_iter()
            .next()
            .ok_or_else(|| "Enter a hostname and an address".to_string())
    }
}
