use std::fmt::Write;

use hickory_proto::rr::Name;

use crate::config::{Protocol, SharedConfig, Upstream};
use crate::errors::ImportError;
use crate::overrides::Overrides;
use crate::store::{SaveOutcome, Writer};
use crate::validate::{Issue, Severity};
use crate::zone::Zone;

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

    /// Record a blocking issue.
    pub(super) fn add_error(&mut self, name: Option<Name>, message: String) {
        self.issues.push(Issue {
            severity: Severity::Error,
            name,
            message,
        });
    }

    /// Record something that was not imported, once.
    pub(super) fn note_ignored(&mut self, what: String) {
        if !self.ignored.contains(&what) {
            self.ignored.push(what);
        }
    }

    /// The text the operator reads before `--apply`.
    pub fn summary(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "Zones: {}", self.zones.len());
        for (name, z) in &self.zones {
            let _ = writeln!(out, "  {name} ({} records)", z.record_count());
        }
        let _ = writeln!(out, "Overrides: {}", self.overrides.entries.len());
        let _ = writeln!(out, "Forward zones: {}", self.shared.forwards.len());
        for f in &self.shared.forwards {
            let _ = writeln!(out, "  {} -> {}", f.name, Self::upstream_list(&f.upstreams));
        }
        let _ = writeln!(
            out,
            "Default upstreams: {}",
            Self::upstream_list(&self.shared.default_upstreams)
        );
        let _ = writeln!(
            out,
            "Cache: max_ttl {}, size {}",
            self.shared.cache.max_ttl, self.shared.cache.size
        );
        let _ = writeln!(out, "Ignored: {}", self.ignored.len());
        for i in &self.ignored {
            let _ = writeln!(out, "  {i}");
        }
        let _ = writeln!(out, "Issues: {}", self.issues.len());
        for i in &self.issues {
            let level = match i.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
            };
            let _ = writeln!(out, "  {level}: {}", i.message);
        }
        out
    }

    /// Write the plan to KV. Refuses, and writes nothing, when an error issue exists or a target
    /// key is already there.
    pub async fn apply(&self, writer: &Writer) -> Result<(), ImportError> {
        if self.has_errors() {
            return Err(ImportError::Refused(
                "the plan has errors; fix them and run again".into(),
            ));
        }
        let mut keys: Vec<String> = self
            .zones
            .iter()
            .map(|(n, _)| format!("zones/{}", Self::label(n)))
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
        for (name, z) in &self.zones {
            Self::saved(
                &format!("zone {name}"),
                writer.create_zone(name, z.clone()).await?,
            )?;
        }
        Self::saved(
            "overrides",
            writer
                .save_overrides(&self.overrides, 0, self.overrides.is_empty())
                .await?,
        )?;
        Self::saved("shared.hcl", writer.save_shared(&self.shared, 0).await?)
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
}
