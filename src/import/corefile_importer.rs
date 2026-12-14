use std::net::IpAddr;
use std::path::Path;

use hickory_proto::rr::Name;

use super::ImportPlan;
use super::corefile_node::CorefileNode;
use crate::config::{ForwardZone, SharedConfig};
use crate::errors::ImportError;
use crate::overrides::Overrides;
use crate::validate::Validator;
use crate::zone::Zone;

pub struct CorefileImporter;

impl CorefileImporter {
    /// Read a Corefile and the zone files it names into a plan. Nothing is written.
    pub fn read(path: &Path) -> Result<ImportPlan, ImportError> {
        let text = std::fs::read_to_string(path).map_err(|source| ImportError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let base = path.parent().unwrap_or(Path::new("."));
        let nodes = CorefileNode::parse_all(&text)?;

        let mut plan = ImportPlan {
            zones: Vec::new(),
            overrides: Overrides::default(),
            shared: SharedConfig {
                forwards: Vec::new(),
                default_upstreams: Vec::new(),
                cache: Default::default(),
            },
            issues: Vec::new(),
            ignored: Vec::new(),
        };

        for block in &nodes {
            let site = block.words.first().cloned().unwrap_or_default();
            let (zone_label, has_scheme) = Self::site_zone(&site);
            if !block.has_block || has_scheme || (zone_label == "." && block.is_relay()) {
                plan.note_ignored(format!("block {site}"));
                continue;
            }
            for d in &block.children {
                Self::directive(&mut plan, base, &site, &zone_label, d);
            }
        }

        for (_, z) in &plan.zones {
            plan.issues.extend(Validator::zone(z));
        }
        plan.issues.extend(Validator::overrides(&plan.overrides));
        plan.issues.extend(Validator::shared(&plan.shared));
        Ok(plan)
    }

    /// Zone label of a site address: `lexa:1054` -> `lexa`, `tls://.:853` -> `.`.
    fn site_zone(site: &str) -> (String, bool) {
        let (scheme, rest) = match site.split_once("://") {
            Some((_, r)) => (true, r),
            None => (false, site),
        };
        let zone = match rest.rsplit_once(':') {
            Some((z, port)) if port.chars().all(|c| c.is_ascii_digit()) => z,
            _ => rest,
        };
        (zone.to_string(), scheme)
    }

    fn fqdn(label: &str) -> Result<Name, String> {
        let mut name = Name::from_ascii(label).map_err(|e| format!("zone name `{label}`: {e}"))?;
        name.set_fqdn(true);
        Ok(name.to_lowercase())
    }

    fn directive(
        plan: &mut ImportPlan,
        base: &Path,
        site: &str,
        zone_label: &str,
        d: &CorefileNode,
    ) {
        let Some(plugin) = d.plugin() else {
            return;
        };
        match plugin {
            "hosts" => {
                for line in &d.children {
                    let text = line.words.join(" ");
                    if line
                        .words
                        .first()
                        .is_some_and(|w| w.parse::<IpAddr>().is_ok())
                    {
                        match Overrides::parse(&text) {
                            Ok(o) => plan.overrides.entries.extend(o.entries),
                            Err(e) => {
                                plan.add_error(None, format!("hosts entry `{text}`: {e}"));
                            }
                        }
                    } else if !matches!(line.plugin(), Some("fallthrough")) {
                        plan.note_ignored(format!("plugin hosts/{}", line.words.join(" ")));
                    }
                }
            }
            "file" => Self::file_zone(plan, base, zone_label, d),
            "forward" => {
                for c in &d.children {
                    let name = c.plugin().unwrap_or("");
                    if name != "tls_servername" {
                        plan.note_ignored(format!("plugin {name}"));
                    }
                }
                let upstreams = match d.forward_upstreams() {
                    Ok(u) => u,
                    Err(m) => {
                        plan.add_error(None, format!("{site}: {m}"));
                        return;
                    }
                };
                if zone_label == "." {
                    plan.shared.default_upstreams.extend(upstreams);
                } else {
                    match Name::from_ascii(zone_label) {
                        Ok(name) => plan.shared.forwards.push(ForwardZone { name, upstreams }),
                        Err(e) => {
                            plan.add_error(None, format!("{site}: zone name `{zone_label}`: {e}"))
                        }
                    }
                }
            }
            "cache" => {
                if let Some(ttl) = d.words.get(1).and_then(|w| w.parse::<u32>().ok()) {
                    plan.shared.cache.max_ttl = ttl;
                }
            }
            other => plan.note_ignored(format!("plugin {other}")),
        }
    }

    fn file_zone(plan: &mut ImportPlan, base: &Path, zone_label: &str, d: &CorefileNode) {
        let Some(file) = d.words.get(1) else {
            plan.add_error(None, "`file` has no path".into());
            return;
        };
        let label = d.words.get(2).map_or(zone_label, String::as_str);
        let name = match Self::fqdn(label) {
            Ok(n) => n,
            Err(m) => {
                plan.add_error(None, m);
                return;
            }
        };
        if plan.zones.iter().any(|(n, _)| *n == name) {
            plan.add_error(Some(name.clone()), format!("zone {name} is listed twice"));
            return;
        }
        let path = base.join(file);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                plan.add_error(
                    Some(name),
                    format!("cannot read zone file {}: {e}", path.display()),
                );
                return;
            }
        };
        // The zone parser keeps one CNAME per name and drops the rest, so look in the text.
        for dup in Self::duplicate_cnames(&name, &text) {
            plan.add_error(
                Some(dup.clone()),
                format!(
                    "{dup} has more than one CNAME in {}; replace them with A records, one for each address",
                    path.display()
                ),
            );
        }
        match Zone::parse(&name.to_ascii(), &text) {
            Ok(z) => plan.zones.push((name, z)),
            Err(e) => plan.add_error(Some(name), format!("zone file {}: {e}", path.display())),
        }
    }

    /// Names that have two or more CNAME lines in zone text.
    fn duplicate_cnames(origin: &Name, text: &str) -> Vec<Name> {
        let mut cur_origin = origin.to_ascii();
        let mut owner = cur_origin.clone();
        let mut seen: Vec<Name> = Vec::new();
        let mut dups: Vec<Name> = Vec::new();
        for raw in text.lines() {
            let line = raw.split(';').next().unwrap_or("");
            let mut tokens = line.split_whitespace();
            let Some(first) = tokens.next() else {
                continue;
            };
            if first.eq_ignore_ascii_case("$ORIGIN") {
                if let Some(o) = tokens.next() {
                    cur_origin = o.to_ascii_lowercase();
                }
                continue;
            }
            if first.starts_with('$') {
                continue;
            }
            let mut rest: Vec<&str> = tokens.collect();
            if line.starts_with(char::is_whitespace) {
                rest.insert(0, first);
            } else {
                owner = if first == "@" {
                    cur_origin.clone()
                } else if first.ends_with('.') {
                    first.to_ascii_lowercase()
                } else {
                    format!("{}.{cur_origin}", first.to_ascii_lowercase())
                };
            }
            let is_cname = rest
                .iter()
                .find(|t| !t.bytes().all(|b| b.is_ascii_digit()) && !t.eq_ignore_ascii_case("IN"))
                .is_some_and(|t| t.eq_ignore_ascii_case("CNAME"));
            if !is_cname {
                continue;
            }
            if let Ok(name) = Self::fqdn(&owner) {
                if seen.contains(&name) {
                    if !dups.contains(&name) {
                        dups.push(name);
                    }
                } else {
                    seen.push(name);
                }
            }
        }
        dups
    }
}
