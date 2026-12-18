//! Every rule here guards against a bad or empty write wiping live DNS data. When a rule
//! fires, the last good value stays and a `Problem` is reported.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hickory_proto::rr::Name;

use super::{ApplyOutcome, Problem, ProblemKind, Seen, SeenMap};
use crate::config::SharedConfig;
use crate::consul::{KvEntry, KvList};
use crate::dns::Snapshot;
use crate::overrides::Overrides;
use crate::zone::Zone;

/// KV flag bit 1: the writer confirms a bulk record removal.
pub const FLAG_CONFIRM_BULK: u64 = 1;
/// KV flag bit 2: the writer means the value to be empty.
pub const FLAG_INTENTIONAL_EMPTY: u64 = 2;

/// A tombstone older than this no longer authorizes a delete.
const TOMBSTONE_LIFE: Duration = Duration::from_secs(30 * 86_400);

pub struct Applier;

impl Applier {
    fn problem(key: String, kind: ProblemKind, detail: impl Into<String>) -> Problem {
        Problem {
            key,
            kind,
            detail: detail.into(),
        }
    }

    /// A zone name that is safe as a KV key part and as a file name: dot-separated labels of
    /// letters, digits, `-`, `_` and `*`. No empty name, no root, no empty label, no separators.
    pub(crate) fn is_valid_zone_name(name: &str) -> bool {
        let n = name.strip_suffix('.').unwrap_or(name);
        !n.is_empty()
            && n.split('.').all(|l| {
                !l.is_empty()
                    && l.len() <= 63
                    && l.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'*'))
            })
    }

    /// Absolute, lowercase form, so `Example.test` and `example.test.` compare equal.
    fn norm(name: &str) -> Option<Name> {
        if !Self::is_valid_zone_name(name) {
            return None;
        }
        let mut n = Name::from_ascii(name).ok()?.to_lowercase();
        n.set_fqdn(true);
        Some(n)
    }

    fn text(e: &KvEntry) -> Result<&str, String> {
        std::str::from_utf8(&e.value).map_err(|_| "value is not UTF-8 text".to_string())
    }

    fn same(a: &Snapshot, b: &Snapshot) -> bool {
        a.overrides == b.overrides && a.zones == b.zones && a.shared == b.shared
    }

    /// `apply` with no memory of earlier KV values: the base is the served snapshot.
    pub fn apply(current: &Snapshot, kv: &KvList, prefix: &str, now: SystemTime) -> ApplyOutcome {
        Self::apply_seen(current, kv, prefix, now, &SeenMap::new())
    }

    pub fn apply_seen(
        current: &Snapshot,
        kv: &KvList,
        prefix: &str,
        now: SystemTime,
        seen: &SeenMap,
    ) -> ApplyOutcome {
        let mut seen_next = seen.clone();
        let mut zones_kv: BTreeMap<Name, &KvEntry> = BTreeMap::new();
        let mut tombstones: BTreeMap<Name, SystemTime> = BTreeMap::new();
        let mut overrides_kv = None;
        let mut shared_kv = None;
        let mut bad_zone_keys = Vec::new();
        for e in &kv.entries {
            let Some(rel) = e.key.strip_prefix(prefix) else {
                continue;
            };
            if let Some(z) = rel.strip_prefix("zones/") {
                match Self::norm(z) {
                    Some(n) => {
                        zones_kv.insert(n, e);
                    }
                    None => bad_zone_keys.push(e.key.clone()),
                }
            } else if let Some(z) = rel.strip_prefix("deleted/") {
                let ms = std::str::from_utf8(&e.value)
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok());
                if let (Some(n), Some(ms)) = (Self::norm(z), ms) {
                    tombstones.insert(n, UNIX_EPOCH + Duration::from_millis(ms));
                }
            } else if rel == "overrides" {
                overrides_kv = Some(e);
            } else if rel == "shared.hcl" {
                shared_kv = Some(e);
            }
            // history/, nodes/ and anything else never enter the snapshot.
        }

        let mut problems: Vec<Problem> = bad_zone_keys
            .into_iter()
            .map(|k| Self::problem(k, ProblemKind::ParseFailed, "zone name is not valid"))
            .collect();

        // A whole-prefix wipe: no zones, no overrides, no tombstones. Hold everything.
        let wiped = zones_kv.is_empty() && overrides_kv.is_none() && tombstones.is_empty();
        let has_data = !current.zones.is_empty() || !current.overrides.is_empty();
        if wiped && has_data {
            problems.push(Self::problem(
                prefix.to_string(),
                ProblemKind::MissingFromConsul,
                "the prefix holds no zones and no overrides; keeping the local data",
            ));
            return ApplyOutcome {
                snapshot: current.clone(),
                problems,
                changed: false,
                seen: seen_next,
            };
        }

        let mut next = current.clone();

        // Zones present in KV.
        for (name, e) in &zones_kv {
            let key = e.key.clone();
            let parsed = Self::text(e)
                .map_err(|m| m.to_string())
                .and_then(|t| Zone::parse(&name.to_ascii(), t).map_err(|er| er.to_string()));
            let new: Zone = match parsed {
                Ok(z) => z,
                Err(detail) => {
                    problems.push(Self::problem(key, ProblemKind::ParseFailed, detail));
                    continue;
                }
            };
            let now_n = new.record_count();
            // The base is the last KV value this node saw for the key (as the Writer measures it).
            // An unchanged value keeps the base it was judged against, so a hold stays held.
            let base = match seen.get(name) {
                Some(s) if s.index == e.modify_index => Some(s.base),
                Some(s) => Some(s.count),
                None => current.zones.get(name).map(|z| z.record_count()),
            };
            seen_next.insert(
                name.clone(),
                Seen {
                    index: e.modify_index,
                    count: now_n,
                    base: base.unwrap_or(now_n),
                },
            );
            if current.zones.contains_key(name) {
                let was = base.unwrap_or(now_n);
                if (was.saturating_sub(now_n)) * 2 > was && e.flags & FLAG_CONFIRM_BULK == 0 {
                    problems.push(Self::problem(
                        key,
                        ProblemKind::BulkWithoutFlag,
                        format!("change would cut {was} records to {now_n}; set flag 1 to confirm"),
                    ));
                    continue;
                }
            }
            next.zones.insert(name.clone(), new);
        }

        // Local zones gone from KV.
        let missing: Vec<Name> = current
            .zones
            .keys()
            .filter(|n| !zones_kv.contains_key(*n))
            .cloned()
            .collect();
        for name in missing {
            let key = format!("{prefix}zones/{}", name.to_ascii().trim_end_matches('.'));
            match tombstones.get(&name) {
                None => problems.push(Self::problem(
                    key,
                    ProblemKind::DeleteWithoutTombstone,
                    "zone is gone from Consul and has no tombstone; keeping it",
                )),
                Some(at) => {
                    // A tombstone from the future counts as fresh.
                    let age = now.duration_since(*at).unwrap_or_default();
                    if age < TOMBSTONE_LIFE {
                        next.zones.remove(&name);
                    } else {
                        problems.push(Self::problem(
                            key,
                            ProblemKind::MissingFromConsul,
                            "zone is gone from Consul and its tombstone is older than 30 days; keeping it",
                        ));
                    }
                }
            }
        }

        // Overrides.
        let okey = format!("{prefix}overrides");
        match overrides_kv {
            None => {
                if !current.overrides.is_empty() {
                    problems.push(Self::problem(
                        okey,
                        ProblemKind::EmptyWithoutFlag,
                        "overrides are gone from Consul; keeping them",
                    ));
                }
            }
            Some(e) => match Self::text(e)
                .and_then(|t| Overrides::parse(t).map_err(|er| er.to_string()))
            {
                Err(detail) => problems.push(Self::problem(okey, ProblemKind::ParseFailed, detail)),
                Ok(o) => {
                    if o.is_empty()
                        && !current.overrides.is_empty()
                        && e.flags & FLAG_INTENTIONAL_EMPTY == 0
                    {
                        problems.push(Self::problem(
                            okey,
                            ProblemKind::EmptyWithoutFlag,
                            "overrides are empty; set flag 2 to confirm",
                        ));
                    } else {
                        next.overrides = o;
                    }
                }
            },
        }

        // Shared settings.
        let skey = format!("{prefix}shared.hcl");
        match shared_kv {
            None => problems.push(Self::problem(
                skey,
                ProblemKind::EmptyWithoutFlag,
                "shared.hcl is missing from Consul; keeping the current settings",
            )),
            Some(e) => {
                match Self::text(e)
                    .and_then(|t| SharedConfig::parse(t).map_err(|er| er.to_string()))
                {
                    Err(detail) => {
                        problems.push(Self::problem(skey, ProblemKind::ParseFailed, detail))
                    }
                    Ok(s) => {
                        if s.default_upstreams.is_empty()
                            && !current.shared.default_upstreams.is_empty()
                            && e.flags & FLAG_INTENTIONAL_EMPTY == 0
                        {
                            problems.push(Self::problem(
                                skey,
                                ProblemKind::EmptyWithoutFlag,
                                "shared.hcl has no default upstreams; set flag 2 to confirm",
                            ));
                        } else {
                            next.shared = s;
                        }
                    }
                }
            }
        }

        let changed = !Self::same(current, &next);
        ApplyOutcome {
            snapshot: next,
            problems,
            changed,
            seen: seen_next,
        }
    }

    /// Keys of KV entries that count for change detection: everything but `nodes/`, `acme/`
    /// and `tokens/`.
    pub fn data_signature(kv: &KvList, prefix: &str) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let nodes = format!("{prefix}nodes/");
        let acme = format!("{prefix}acme/");
        let tokens = format!("{prefix}tokens/");
        let keys: BTreeSet<(&str, u64, u64)> = kv
            .entries
            .iter()
            .filter(|e| {
                !e.key.starts_with(&nodes)
                    && !e.key.starts_with(&acme)
                    && !e.key.starts_with(&tokens)
            })
            .map(|e| (e.key.as_str(), e.modify_index, e.flags))
            .collect();
        keys.hash(&mut h);
        h.finish()
    }
}
