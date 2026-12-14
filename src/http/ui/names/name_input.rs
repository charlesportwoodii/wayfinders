use hickory_proto::rr::Name;

use crate::errors::NameError;

pub struct NameInput;

impl NameInput {
    /// An owner name inside `origin`.
    ///
    /// `@` is the origin. A name ending in `.` is absolute and must sit inside the origin. A name
    /// that already ends with the origin (at a label border) is taken as absolute. Anything else
    /// is relative to the origin. The result is absolute and lowercase.
    pub fn normalize(input: &str, origin: &Name) -> Result<Name, NameError> {
        let name = Self::resolve(input, origin)?;
        if !origin.zone_of(&name) {
            return Err(NameError::OutsideZone(format!(
                "`{}` is not inside {origin}",
                input.trim()
            )));
        }
        Ok(name)
    }

    /// A name used as a value (CNAME, MX, SRV, NS target). Same forms as `normalize`, but an
    /// absolute name may be outside the zone.
    pub fn target(input: &str, origin: &Name) -> Result<Name, NameError> {
        Self::resolve(input, origin)
    }

    /// The target of a CNAME, NS, MX or SRV record. A name with a dot in it is a full name (a
    /// trailing dot is optional), `@` is the origin, and a single label is inside the zone.
    pub fn record_target(input: &str, origin: &Name) -> Result<Name, NameError> {
        let s = input.trim();
        if s.contains('.') {
            let full = if s.ends_with('.') {
                s.to_string()
            } else {
                format!("{s}.")
            };
            return Self::resolve(&full, origin);
        }
        Self::resolve(s, origin)
    }

    fn resolve(input: &str, origin: &Name) -> Result<Name, NameError> {
        let s = input.trim().to_ascii_lowercase();
        if s.is_empty() {
            return Err(NameError::Empty);
        }
        if s == "@" {
            return Ok(origin.to_lowercase());
        }
        let (body, absolute) = match s.strip_suffix('.') {
            Some(b) => (b, true),
            None => (s.as_str(), false),
        };
        let bad = || NameError::Invalid(format!("`{}` is not a valid name", input.trim()));
        let labels_ok = !body.is_empty()
            && body.split('.').all(|l| {
                !l.is_empty()
                    && l.len() <= 63
                    && l.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'*'))
            });
        if !labels_ok {
            return Err(bad());
        }
        let o = origin.to_lowercase().to_ascii();
        let o = o.trim_end_matches('.');
        let full = if absolute || body == o || body.ends_with(&format!(".{o}")) {
            format!("{body}.")
        } else {
            format!("{body}.{o}.")
        };
        let mut name = Name::from_ascii(&full).map_err(|_| bad())?;
        name.set_fqdn(true);
        Ok(name.to_lowercase())
    }
}
