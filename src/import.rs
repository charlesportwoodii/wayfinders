//! One-time import of a CoreDNS Corefile into Consul KV.
//!
//! Understood: server blocks `<zone>:<port>` with `forward`, `hosts { ... }`, `file <path> <zone>`
//! and `cache <n>`. Blocks that only relay to a local address, blocks with a scheme (`tls://`),
//! and all other plugins are ignored and listed in the summary.

use std::fmt::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};

use hickory_proto::rr::Name;

use crate::config::{ForwardZone, Protocol, SharedConfig, Upstream};
use crate::overrides::Overrides;
use crate::store::write::{SaveOutcome, WriteError, Writer};
use crate::validate::{self, Issue, Severity};
use crate::zone::{self, Zone};

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("Corefile: {0}")]
    Syntax(String),
    #[error("import refused: {0}")]
    Refused(String),
    #[error(transparent)]
    Write(#[from] WriteError),
}

#[derive(Debug, Clone)]
pub struct ImportPlan {
    pub zones: Vec<(Name, Zone)>,
    pub overrides: Overrides,
    pub shared: SharedConfig,
    pub issues: Vec<Issue>,
    /// Blocks and plugins that were not imported.
    pub ignored: Vec<String>,
}

impl ImportPlan {
    pub fn has_errors(&self) -> bool {
        self.issues.iter().any(|i| i.severity == Severity::Error)
    }
}

/// One Corefile line group: the words of the line and, when it opens `{`, the lines inside.
#[derive(Debug, Default)]
struct Node {
    words: Vec<String>,
    children: Vec<Node>,
    has_block: bool,
}

fn parse_nodes(text: &str) -> Result<Vec<Node>, ImportError> {
    let mut stack = vec![Node::default()];
    for (i, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("");
        let spaced = line.replace('{', " { ").replace('}', " } ");
        let mut words: Vec<String> = spaced.split_whitespace().map(String::from).collect();
        if words.is_empty() {
            continue;
        }
        if words[0] == "}" {
            if stack.len() < 2 {
                return Err(ImportError::Syntax(format!(
                    "line {}: unexpected `}}`",
                    i + 1
                )));
            }
            let done = stack.pop().expect("stack has two or more nodes");
            stack.last_mut().expect("root stays").children.push(done);
            continue;
        }
        let opens = words.last().is_some_and(|w| w == "{");
        if opens {
            words.pop();
        }
        let node = Node {
            words,
            children: Vec::new(),
            has_block: opens,
        };
        if opens {
            stack.push(node);
        } else {
            stack.last_mut().expect("root stays").children.push(node);
        }
    }
    if stack.len() != 1 {
        return Err(ImportError::Syntax("a `{` is never closed".into()));
    }
    Ok(stack.pop().expect("root").children)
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

fn parse_upstream(word: &str, tls_name: Option<&str>) -> Result<Upstream, String> {
    let (protocol, rest) = if let Some(r) = word.strip_prefix("tls://") {
        (Protocol::Tls, r)
    } else {
        (Protocol::Udp, word.strip_prefix("dns://").unwrap_or(word))
    };
    let default_port = if protocol == Protocol::Tls { 853 } else { 53 };
    let addr = rest
        .parse::<SocketAddr>()
        .ok()
        .or_else(|| {
            rest.trim_matches(['[', ']'])
                .parse::<IpAddr>()
                .ok()
                .map(|ip| SocketAddr::new(ip, default_port))
        })
        .ok_or_else(|| format!("upstream `{word}` is not an IP address with an optional port"))?;
    Ok(Upstream {
        addr,
        protocol,
        tls_name: (protocol == Protocol::Tls)
            .then(|| tls_name.map(String::from))
            .flatten(),
    })
}

fn fqdn(label: &str) -> Result<Name, String> {
    let mut name = Name::from_ascii(label).map_err(|e| format!("zone name `{label}`: {e}"))?;
    name.set_fqdn(true);
    Ok(name.to_lowercase())
}

fn error(name: Option<Name>, message: String) -> Issue {
    Issue {
        severity: Severity::Error,
        name,
        message,
    }
}

fn note_ignored(ignored: &mut Vec<String>, what: String) {
    if !ignored.contains(&what) {
        ignored.push(what);
    }
}

/// The upstreams named by a `forward` node, or the first problem found.
fn forward_upstreams(node: &Node) -> Result<Vec<Upstream>, String> {
    let tls_name = node
        .children
        .iter()
        .find(|c| c.words.first().is_some_and(|w| w == "tls_servername"))
        .and_then(|c| c.words.get(1))
        .map(String::as_str);
    node.words
        .iter()
        .skip(2)
        .map(|w| parse_upstream(w, tls_name))
        .collect()
}

fn is_relay(block: &Node) -> bool {
    let mut forwards = block
        .children
        .iter()
        .filter(|c| c.words.first().is_some_and(|w| w == "forward"))
        .peekable();
    let only_forwards = !block
        .children
        .iter()
        .any(|c| matches!(c.words.first().map(String::as_str), Some("hosts" | "file")));
    only_forwards
        && forwards.peek().is_some()
        && forwards.all(|f| {
            forward_upstreams(f)
                .is_ok_and(|u| !u.is_empty() && u.iter().all(|u| u.addr.ip().is_loopback()))
        })
}

pub fn read_corefile(path: &Path) -> Result<ImportPlan, ImportError> {
    let text = std::fs::read_to_string(path).map_err(|source| ImportError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let base = path.parent().unwrap_or(Path::new("."));
    let nodes = parse_nodes(&text)?;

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
        let (zone_label, has_scheme) = site_zone(&site);
        if !block.has_block || has_scheme || (zone_label == "." && is_relay(block)) {
            note_ignored(&mut plan.ignored, format!("block {site}"));
            continue;
        }
        for d in &block.children {
            directive(&mut plan, base, &site, &zone_label, d);
        }
    }

    for (_, z) in &plan.zones {
        plan.issues.extend(validate::zone(z));
    }
    plan.issues.extend(validate::overrides(&plan.overrides));
    plan.issues.extend(validate::shared(&plan.shared));
    Ok(plan)
}

fn directive(plan: &mut ImportPlan, base: &Path, site: &str, zone_label: &str, d: &Node) {
    let Some(plugin) = d.words.first().map(String::as_str) else {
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
                        Err(e) => plan
                            .issues
                            .push(error(None, format!("hosts entry `{text}`: {e}"))),
                    }
                } else if !matches!(line.words.first().map(String::as_str), Some("fallthrough")) {
                    note_ignored(
                        &mut plan.ignored,
                        format!("plugin hosts/{}", line.words.join(" ")),
                    );
                }
            }
        }
        "file" => file_zone(plan, base, zone_label, d),
        "forward" => {
            for c in &d.children {
                let name = c.words.first().map_or("", String::as_str);
                if name != "tls_servername" {
                    note_ignored(&mut plan.ignored, format!("plugin {name}"));
                }
            }
            let upstreams = match forward_upstreams(d) {
                Ok(u) => u,
                Err(m) => {
                    plan.issues.push(error(None, format!("{site}: {m}")));
                    return;
                }
            };
            if zone_label == "." {
                plan.shared.default_upstreams.extend(upstreams);
            } else {
                match Name::from_ascii(zone_label) {
                    Ok(name) => plan.shared.forwards.push(ForwardZone { name, upstreams }),
                    Err(e) => plan.issues.push(error(
                        None,
                        format!("{site}: zone name `{zone_label}`: {e}"),
                    )),
                }
            }
        }
        "cache" => {
            if let Some(ttl) = d.words.get(1).and_then(|w| w.parse::<u32>().ok()) {
                plan.shared.cache.max_ttl = ttl;
            }
        }
        other => note_ignored(&mut plan.ignored, format!("plugin {other}")),
    }
}

fn file_zone(plan: &mut ImportPlan, base: &Path, zone_label: &str, d: &Node) {
    let Some(file) = d.words.get(1) else {
        plan.issues.push(error(None, "`file` has no path".into()));
        return;
    };
    let label = d.words.get(2).map_or(zone_label, String::as_str);
    let name = match fqdn(label) {
        Ok(n) => n,
        Err(m) => {
            plan.issues.push(error(None, m));
            return;
        }
    };
    if plan.zones.iter().any(|(n, _)| *n == name) {
        plan.issues.push(error(
            Some(name.clone()),
            format!("zone {name} is listed twice"),
        ));
        return;
    }
    let path = base.join(file);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            plan.issues.push(error(
                Some(name),
                format!("cannot read zone file {}: {e}", path.display()),
            ));
            return;
        }
    };
    // The zone parser keeps one CNAME per name and drops the rest, so look in the text.
    for dup in duplicate_cnames(&name, &text) {
        plan.issues.push(error(
            Some(dup.clone()),
            format!(
                "{dup} has more than one CNAME in {}; replace them with A records, one for each address",
                path.display()
            ),
        ));
    }
    match zone::parse(&name.to_ascii(), &text) {
        Ok(z) => plan.zones.push((name, z)),
        Err(e) => plan.issues.push(error(
            Some(name),
            format!("zone file {}: {e}", path.display()),
        )),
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
        if let Ok(name) = fqdn(&owner) {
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

/// The text the operator reads before `--apply`.
pub fn summary(plan: &ImportPlan) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Zones: {}", plan.zones.len());
    for (name, z) in &plan.zones {
        let _ = writeln!(out, "  {name} ({} records)", z.record_count());
    }
    let _ = writeln!(out, "Overrides: {}", plan.overrides.entries.len());
    let _ = writeln!(out, "Forward zones: {}", plan.shared.forwards.len());
    for f in &plan.shared.forwards {
        let _ = writeln!(out, "  {} -> {}", f.name, upstream_list(&f.upstreams));
    }
    let _ = writeln!(
        out,
        "Default upstreams: {}",
        upstream_list(&plan.shared.default_upstreams)
    );
    let _ = writeln!(
        out,
        "Cache: max_ttl {}, size {}",
        plan.shared.cache.max_ttl, plan.shared.cache.size
    );
    let _ = writeln!(out, "Ignored: {}", plan.ignored.len());
    for i in &plan.ignored {
        let _ = writeln!(out, "  {i}");
    }
    let _ = writeln!(out, "Issues: {}", plan.issues.len());
    for i in &plan.issues {
        let level = match i.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        let _ = writeln!(out, "  {level}: {}", i.message);
    }
    out
}

fn upstream_list(list: &[Upstream]) -> String {
    list.iter()
        .map(|u| match u.protocol {
            Protocol::Tls => format!(
                "tls://{} ({})",
                u.addr,
                u.tls_name.as_deref().unwrap_or("no name")
            ),
            _ => u.addr.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn label(name: &Name) -> String {
    name.to_lowercase()
        .to_ascii()
        .trim_end_matches('.')
        .to_string()
}

fn saved(what: &str, out: SaveOutcome) -> Result<(), ImportError> {
    match out {
        SaveOutcome::Saved { .. } => Ok(()),
        other => Err(ImportError::Refused(format!(
            "{what} was not saved: {other:?}"
        ))),
    }
}

/// Write the plan to KV. Refuses, and writes nothing, when an error issue exists or a target
/// key is already there.
pub async fn apply(plan: &ImportPlan, writer: &Writer) -> Result<(), ImportError> {
    if plan.has_errors() {
        return Err(ImportError::Refused(
            "the plan has errors; fix them and run again".into(),
        ));
    }
    let mut keys: Vec<String> = plan
        .zones
        .iter()
        .map(|(n, _)| format!("zones/{}", label(n)))
        .collect();
    keys.push("overrides".into());
    keys.push("shared.hcl".into());
    let mut existing = Vec::new();
    for key in &keys {
        if writer.read(key).await?.is_some() {
            existing.push(key.as_str());
        }
    }
    if !existing.is_empty() {
        return Err(ImportError::Refused(format!(
            "these keys already exist: {}",
            existing.join(", ")
        )));
    }
    for (name, z) in &plan.zones {
        saved(
            &format!("zone {name}"),
            writer.create_zone(name, z.clone()).await?,
        )?;
    }
    saved(
        "overrides",
        writer
            .save_overrides(&plan.overrides, 0, plan.overrides.is_empty())
            .await?,
    )?;
    saved("shared.hcl", writer.save_shared(&plan.shared, 0).await?)
}
