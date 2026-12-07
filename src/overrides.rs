//! Overrides: fixed name -> IP entries, stored in `/etc/hosts` format.

use std::fmt::Write;
use std::net::IpAddr;

use hickory_proto::rr::Name;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OverrideError {
    #[error("line {line}: `{value}` is not a valid IP address")]
    BadIp { line: usize, value: String },
    #[error("line {line}: `{value}` is not a valid host name")]
    BadName { line: usize, value: String },
    #[error("line {line}: the IP address has no host name")]
    NoNames { line: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverrideEntry {
    pub ip: IpAddr,
    pub names: Vec<Name>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overrides {
    pub entries: Vec<OverrideEntry>,
}

impl Overrides {
    /// Parse hosts-format text. Lines that hold only a comment are skipped.
    pub fn parse(text: &str) -> Result<Overrides, OverrideError> {
        let mut entries = Vec::new();
        for (i, raw) in text.lines().enumerate() {
            let line = i + 1;
            let (body, note) = match raw.split_once('#') {
                Some((b, n)) => {
                    let n = n.trim();
                    (b, (!n.is_empty()).then(|| n.to_string()))
                }
                None => (raw, None),
            };
            let mut words = body.split_whitespace();
            let Some(ip_text) = words.next() else {
                continue;
            };
            let ip = ip_text
                .parse::<IpAddr>()
                .map_err(|_| OverrideError::BadIp {
                    line,
                    value: ip_text.to_string(),
                })?;
            let mut names = Vec::new();
            for w in words {
                let name = Name::from_ascii(w)
                    .ok()
                    .filter(|_| crate::validate::is_hostname(w))
                    .ok_or_else(|| OverrideError::BadName {
                        line,
                        value: w.to_string(),
                    })?;
                names.push(name);
            }
            if names.is_empty() {
                return Err(OverrideError::NoNames { line });
            }
            entries.push(OverrideEntry { ip, names, note });
        }
        Ok(Overrides { entries })
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for e in &self.entries {
            let _ = write!(out, "{}", e.ip);
            for n in &e.names {
                let _ = write!(out, " {}", n.to_ascii());
            }
            if let Some(note) = &e.note {
                let _ = write!(out, " # {note}");
            }
            out.push('\n');
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
