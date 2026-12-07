//! Checks that run before any save. They return issues and never panic.

use std::collections::HashMap;

use hickory_proto::rr::{Name, RData, RecordType};

use crate::config::{Protocol, SharedConfig, Upstream};
use crate::overrides::Overrides;
use crate::zone::Zone;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub severity: Severity,
    pub name: Option<Name>,
    pub message: String,
}

impl Issue {
    fn error(name: Option<Name>, message: String) -> Self {
        Self {
            severity: Severity::Error,
            name,
            message,
        }
    }
    fn warning(name: Option<Name>, message: String) -> Self {
        Self {
            severity: Severity::Warning,
            name,
            message,
        }
    }
}

/// True when `s` is a plain host name: labels of 1-63 letters, digits and
/// hyphens, no hyphen at either end, 253 characters at most.
pub fn is_hostname(s: &str) -> bool {
    let s = s.strip_suffix('.').unwrap_or(s);
    if s.is_empty() || s.len() > 253 {
        return false;
    }
    s.split('.').all(|l| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

pub fn zone(z: &Zone) -> Vec<Issue> {
    let mut issues = Vec::new();
    // Per name: (CNAME count, other record count).
    let mut seen: HashMap<&Name, (usize, usize)> = HashMap::new();
    let mut order: Vec<&Name> = Vec::new();

    for r in &z.records {
        let entry = seen.entry(&r.name).or_insert_with(|| {
            order.push(&r.name);
            (0, 0)
        });
        if r.data.record_type() == RecordType::CNAME {
            entry.0 += 1;
        } else {
            entry.1 += 1;
        }

        match &r.data {
            RData::SRV(s) if s.port == 0 => issues.push(Issue::error(
                Some(r.name.clone()),
                "SRV port must be 1 to 65535, not 0".into(),
            )),
            RData::TXT(t) => {
                if let Some(seg) = t.txt_data.iter().find(|s| s.len() > 255) {
                    issues.push(Issue::error(
                        Some(r.name.clone()),
                        format!(
                            "TXT segment is {} bytes; each segment must be 255 bytes or fewer",
                            seg.len()
                        ),
                    ));
                }
            }
            _ => {}
        }
    }

    // Raw records (CAA, PTR, ...) are other data at their name.
    for raw in &z.raw {
        if let Some(entry) = seen.get_mut(&raw.name) {
            entry.1 += 1;
        }
    }

    for name in order {
        let (cnames, others) = seen[name];
        if cnames > 1 {
            issues.push(Issue::error(
                Some(name.clone()),
                format!("{name} has more than one CNAME; a name can have only one"),
            ));
        }
        if cnames > 0 && others > 0 {
            issues.push(Issue::error(
                Some(name.clone()),
                format!(
                    "{name} has a CNAME and other data; a CNAME must be the only record at a name"
                ),
            ));
        }
    }
    issues
}

pub fn overrides(o: &Overrides) -> Vec<Issue> {
    let mut issues = Vec::new();
    for e in &o.entries {
        if e.names.is_empty() {
            issues.push(Issue::error(
                None,
                format!("override for {} has no host name", e.ip),
            ));
        }
        for n in &e.names {
            if !is_hostname(&n.to_ascii()) {
                issues.push(Issue::error(
                    Some(n.clone()),
                    format!("`{n}` is not a valid host name"),
                ));
            }
        }
    }
    issues
}

fn check_upstream(u: &Upstream, where_: &str, issues: &mut Vec<Issue>) {
    if u.protocol == Protocol::Tls && u.tls_name.as_deref().is_none_or(|n| n.trim().is_empty()) {
        issues.push(Issue::warning(
            None,
            format!("{where_}: TLS upstream {} has no TLS server name", u.addr),
        ));
    }
}

pub fn shared(s: &SharedConfig) -> Vec<Issue> {
    let mut issues = Vec::new();
    if s.default_upstreams.is_empty() {
        issues.push(Issue::error(
            None,
            "default upstreams are empty; add at least one upstream".into(),
        ));
    }
    for u in &s.default_upstreams {
        check_upstream(u, "default", &mut issues);
    }
    for f in &s.forwards {
        if f.upstreams.is_empty() {
            issues.push(Issue::error(
                Some(f.name.clone()),
                format!("forward zone {} has no upstreams", f.name),
            ));
        }
        for u in &f.upstreams {
            check_upstream(u, &format!("forward {}", f.name), &mut issues);
        }
    }
    issues
}
