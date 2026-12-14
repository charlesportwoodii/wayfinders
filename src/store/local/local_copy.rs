//! The local copy: the last applied data on disk, so DNS answers before Consul does.
//!
//! Layout under `dir`: `zones/<zone>.db`, `overrides`, `shared.hcl`. Each file is written to a
//! temp file and renamed, so a crash never leaves a half-written file.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::config::SharedConfig;
use crate::dns::Snapshot;
use crate::errors::StoreError;
use crate::overrides::Overrides;
use crate::store::Applier;
use crate::zone::Zone;

#[derive(Debug, Clone)]
pub struct LocalCopy {
    dir: PathBuf,
}

impl LocalCopy {
    pub fn new(dir: PathBuf) -> LocalCopy {
        LocalCopy { dir }
    }

    /// `None` when nothing was saved yet. A damaged file is logged and skipped, so one bad
    /// file never costs the rest of the data. `Err` only when nothing at all is usable.
    pub fn load(&self) -> Result<Option<Snapshot>, StoreError> {
        let mut failures: Vec<String> = Vec::new();
        let mut usable = false;

        let overrides = match Self::read_opt(&self.dir.join("overrides")) {
            Ok(Some(t)) => match Overrides::parse(&t) {
                Ok(o) => {
                    usable = true;
                    o
                }
                Err(e) => {
                    failures.push(format!("overrides: {e}"));
                    Overrides::default()
                }
            },
            Ok(None) => Overrides::default(),
            Err(e) => {
                failures.push(format!("overrides: {e}"));
                Overrides::default()
            }
        };
        let shared = match Self::read_opt(&self.dir.join("shared.hcl")) {
            Ok(Some(t)) => match SharedConfig::parse(&t) {
                Ok(s) => {
                    usable = true;
                    s
                }
                Err(e) => {
                    failures.push(format!("shared.hcl: {e}"));
                    Self::default_shared()
                }
            },
            Ok(None) => Self::default_shared(),
            Err(e) => {
                failures.push(format!("shared.hcl: {e}"));
                Self::default_shared()
            }
        };

        let mut zones = std::collections::BTreeMap::new();
        let zdir = self.dir.join("zones");
        if zdir.is_dir() {
            for ent in fs::read_dir(&zdir)? {
                let path = match ent {
                    Ok(e) => e.path(),
                    Err(e) => {
                        failures.push(format!("zones: {e}"));
                        continue;
                    }
                };
                let Some(stem) = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_suffix(".db"))
                else {
                    continue;
                };
                let loaded = fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|text| {
                        if !Applier::is_valid_zone_name(stem) {
                            return Err("not a valid zone name".to_string());
                        }
                        Zone::parse(&format!("{stem}."), &text).map_err(|e| e.to_string())
                    });
                match loaded {
                    Ok(z) => {
                        usable = true;
                        zones.insert(z.origin.clone(), z);
                    }
                    Err(e) => failures.push(format!("{}: {e}", path.display())),
                }
            }
        }
        for f in &failures {
            curia::warn!("local copy: skipped damaged data", { "detail": f.clone() });
        }
        if !usable {
            return if failures.is_empty() {
                Ok(None)
            } else {
                Err(StoreError::Bad(failures.join("; ")))
            };
        }
        Ok(Some(Snapshot {
            overrides,
            zones,
            shared,
        }))
    }

    /// Writes everything it can. A zone that cannot be written does not stop the others; the
    /// first error is returned at the end.
    pub fn save(&self, s: &Snapshot) -> Result<(), StoreError> {
        let zdir = self.dir.join("zones");
        fs::create_dir_all(&zdir)?;
        let mut first_err: Option<StoreError> = None;
        let mut note = |r: Result<(), StoreError>| {
            if let Err(e) = r {
                first_err.get_or_insert(e);
            }
        };
        let mut keep = std::collections::BTreeSet::new();
        for z in s.zones.values() {
            let origin = z.origin.to_ascii();
            if !Applier::is_valid_zone_name(&origin) {
                note(Err(StoreError::Bad(format!(
                    "zone name `{origin}` is not safe as a file name"
                ))));
                continue;
            }
            let name = Self::zone_file(&origin);
            note(Self::write_atomic(&zdir.join(&name), &z.to_text()));
            keep.insert(name);
        }
        note(Self::write_atomic(
            &self.dir.join("overrides"),
            &s.overrides.to_text(),
        ));
        note(Self::write_atomic(
            &self.dir.join("shared.hcl"),
            &s.shared.to_hcl(),
        ));
        // Drop files of zones that are gone.
        match fs::read_dir(&zdir) {
            Ok(rd) => {
                for ent in rd.flatten() {
                    let path = ent.path();
                    if let Some(n) = path.file_name().and_then(|n| n.to_str())
                        && n.ends_with(".db")
                        && !keep.contains(n)
                    {
                        note(fs::remove_file(&path).map_err(Into::into));
                    }
                }
            }
            Err(e) => note(Err(e.into())),
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn write_atomic(path: &Path, data: &str) -> Result<(), StoreError> {
        let tmp = path.with_extension("tmp");
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(data.as_bytes())?;
            f.sync_all()?;
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }

    fn read_opt(path: &Path) -> Result<Option<String>, StoreError> {
        match fs::read_to_string(path) {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// File name for a zone: no trailing dot (Windows drops it).
    fn zone_file(origin: &str) -> String {
        format!("{}.db", origin.trim_end_matches('.'))
    }

    fn default_shared() -> SharedConfig {
        SharedConfig::parse("").expect("empty shared config parses")
    }
}
