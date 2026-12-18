use serde::Deserialize;

use crate::tokens::{Access, Scope, ScopeSet};

/// The token page's one form: `action` is `mint`, `rotate` or `revoke`.
#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct TokenForm {
    pub action: String,
    pub id: String,
    pub name: String,
    /// `none`, `read` or `write`.
    pub overrides: String,
    /// `none`, `read` or `write`.
    pub zones: String,
    /// Zone names split by commas or spaces. Empty means every zone.
    pub only: String,
    pub confirm: String,
}

impl TokenForm {
    /// The scopes the form asks for. At least one is needed.
    pub fn scopes(&self) -> Result<ScopeSet, String> {
        let mut scopes = Vec::new();
        if let Some(a) = Self::access(&self.overrides, "overrides")? {
            scopes.push(Scope::Overrides(a));
        }
        if let Some(a) = Self::access(&self.zones, "zones")? {
            let names: Vec<&str> = self
                .only
                .split([',', ' '])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if names.is_empty() {
                scopes.push(Scope::Zones(a));
            }
            for n in names {
                let text = format!("zones:{}:{n}", a.as_str());
                let s = Scope::parse(&text).ok_or_else(|| format!("`{n}` is not a zone name"))?;
                if !scopes.contains(&s) {
                    scopes.push(s);
                }
            }
        }
        if !scopes
            .iter()
            .any(|s| matches!(s, Scope::Zones(_) | Scope::Zone(..)))
            && !self.only.trim().is_empty()
        {
            return Err("Pick read or write for zones to limit the token to those zones".into());
        }
        if scopes.is_empty() {
            return Err("Give the token access to overrides, zones, or both".into());
        }
        Ok(ScopeSet::new(scopes))
    }

    fn access(value: &str, what: &str) -> Result<Option<Access>, String> {
        match value {
            "" | "none" => Ok(None),
            v => Access::parse(v)
                .map(Some)
                .ok_or_else(|| format!("`{v}` is not an access level for {what}")),
        }
    }
}
