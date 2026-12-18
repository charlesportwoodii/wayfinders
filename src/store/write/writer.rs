use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::NaiveDate;
use hickory_proto::rr::Name;

use super::committed::Committed;
use super::{HistoryEntry, SaveOutcome};
use crate::config::SharedConfig;
use crate::consul::{Client, TxnOp};
use crate::errors::WriteError;
use crate::overrides::Overrides;
use crate::store::Applier;
use crate::store::{FLAG_CONFIRM_BULK, FLAG_INTENTIONAL_EMPTY};
use crate::validate::{Issue, Severity, Validator};
use crate::zone::Zone;

/// History entries kept per key.
const HISTORY_KEEP: usize = 50;
/// A tombstone older than this is removed.
const TOMBSTONE_LIFE: Duration = Duration::from_secs(30 * 86_400);
/// Upper bound on history-key retries within one save.
const MAX_MS_BUMPS: usize = 10_000;

type Clock = Arc<dyn Fn() -> SystemTime + Send + Sync>;

#[derive(Clone)]
pub struct Writer {
    client: Client,
    prefix: String,
    clock: Clock,
}

impl Writer {
    fn unix_ms(t: SystemTime) -> u64 {
        t.duration_since(UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0)
    }

    /// Lowercase, no trailing dot: the form used in KV keys.
    fn zone_label(name: &Name) -> String {
        name.to_lowercase()
            .to_ascii()
            .trim_end_matches('.')
            .to_string()
    }

    fn blocking(issues: Vec<Issue>) -> Option<SaveOutcome> {
        issues
            .iter()
            .any(|i| i.severity == Severity::Error)
            .then_some(SaveOutcome::Invalid(issues))
    }

    pub fn new(client: Client, prefix: String) -> Writer {
        Writer::with_clock(client, prefix, Arc::new(SystemTime::now))
    }

    /// A writer with its own clock, for tests that need fixed times.
    pub fn with_clock(client: Client, prefix: String, clock: Clock) -> Writer {
        Writer {
            client,
            prefix,
            clock,
        }
    }

    /// The clock's date in UTC.
    pub fn today(&self) -> NaiveDate {
        let days = i32::try_from(Self::unix_ms((self.clock)()) / 86_400_000).unwrap_or(0);
        NaiveDate::from_num_days_from_ce_opt(719_163 + days).unwrap_or_default()
    }

    fn full(&self, rel: &str) -> String {
        format!("{}{rel}", self.prefix)
    }

    /// The value and ModifyIndex of `key`, or `None` when absent.
    pub async fn read(&self, key: &str) -> Result<Option<(Vec<u8>, u64)>, WriteError> {
        let full = self.full(key);
        let l = self.client.list(&full, None).await?;
        Ok(l.entries
            .into_iter()
            .find(|e| e.key == full)
            .map(|e| (e.value, e.modify_index)))
    }

    /// Every key under `rel_prefix`, relative to the store prefix, with its value and
    /// ModifyIndex.
    pub async fn list_indexed(
        &self,
        rel_prefix: &str,
    ) -> Result<Vec<(String, Vec<u8>, u64)>, WriteError> {
        let base = self.full("");
        let l = self.client.list(&self.full(rel_prefix), None).await?;
        Ok(l.entries
            .into_iter()
            .filter_map(|e| {
                Some((
                    e.key.strip_prefix(&base)?.to_string(),
                    e.value,
                    e.modify_index,
                ))
            })
            .collect())
    }

    /// Every key under `rel_prefix` (relative to the configured prefix) with its value.
    pub async fn list(&self, rel_prefix: &str) -> Result<Vec<(String, Vec<u8>)>, WriteError> {
        let base = self.full("");
        let l = self.client.list(&self.full(rel_prefix), None).await?;
        Ok(l.entries
            .into_iter()
            .filter_map(|e| Some((e.key.strip_prefix(&base)?.to_string(), e.value)))
            .collect())
    }

    async fn index_of(&self, key: &str) -> Result<u64, WriteError> {
        Ok(self.read(key).await?.map_or(0, |(_, i)| i))
    }

    /// Run `main_ops` plus a history entry for `old` as one transaction. `key` is the key whose
    /// index must equal `expected`.
    async fn commit(
        &self,
        key: &str,
        expected: u64,
        old: Option<Vec<u8>>,
        main_ops: Vec<TxnOp>,
    ) -> Result<Committed, WriteError> {
        // Each retry takes the next millisecond: another entry holds the one before.
        for ms in (Self::unix_ms((self.clock)())..).take(MAX_MS_BUMPS) {
            let mut ops = main_ops.clone();
            if let Some(old) = &old {
                ops.push(TxnOp::Cas {
                    key: self.full(&format!("history/{key}/{ms}")),
                    value: old.clone(),
                    flags: 0,
                    index: 0,
                });
            }
            if self.client.txn(&ops).await? {
                if old.is_some() {
                    self.prune_history(key).await;
                }
                return Ok(Committed::Saved);
            }
            let current = self.index_of(key).await?;
            if current != expected {
                return Ok(Committed::Conflict(current));
            }
            if old.is_none() {
                return Err(WriteError::Bad("transaction refused".into()));
            }
        }
        Err(WriteError::Bad("no free history slot".into()))
    }

    /// Keep the newest `HISTORY_KEEP` entries. A failure here never undoes a save.
    async fn prune_history(&self, key: &str) {
        let Ok(list) = self.history_keys(key).await else {
            return;
        };
        for (_, full) in list.into_iter().skip(HISTORY_KEEP) {
            if let Err(e) = self.client.delete(&full).await {
                curia::warn!("history prune failed", { "key": full.clone(), "error": e.to_string() });
            }
        }
    }

    /// `(unix ms, full key)` of every history entry, newest first.
    async fn history_keys(&self, key: &str) -> Result<Vec<(u64, String)>, WriteError> {
        let base = self.full(&format!("history/{key}/"));
        let l = self.client.list(&base, None).await?;
        let mut v: Vec<(u64, String)> = l
            .entries
            .into_iter()
            .filter_map(|e| {
                let ms = e.key.strip_prefix(&base)?.parse::<u64>().ok()?;
                Some((ms, e.key))
            })
            .collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.0));
        Ok(v)
    }

    /// Check that `key` is at `expected`, then write `value` with a history entry.
    async fn put(
        &self,
        key: &str,
        value: Vec<u8>,
        flags: u64,
        expected: u64,
        current: Option<(Vec<u8>, u64)>,
    ) -> Result<SaveOutcome, WriteError> {
        let cur_index = current.as_ref().map_or(0, |(_, i)| *i);
        if cur_index != expected {
            return Ok(SaveOutcome::Conflict {
                current_index: cur_index,
            });
        }
        let ops = vec![TxnOp::Cas {
            key: self.full(key),
            value,
            flags,
            index: expected,
        }];
        match self
            .commit(key, expected, current.map(|(v, _)| v), ops)
            .await?
        {
            Committed::Saved => Ok(SaveOutcome::Saved {
                index: self.index_of(key).await?,
            }),
            Committed::Conflict(current_index) => Ok(SaveOutcome::Conflict { current_index }),
        }
    }

    async fn save_zone_inner(
        &self,
        name: &Name,
        mut zone: Zone,
        expected_index: u64,
        confirm_bulk: bool,
        bump: Option<NaiveDate>,
    ) -> Result<SaveOutcome, WriteError> {
        if let Some(out) = Self::blocking(Validator::zone(&zone)) {
            return Ok(out);
        }
        if let Some(today) = bump {
            zone.bump_serial(today);
        }
        let key = format!("zones/{}", Self::zone_label(name));
        let current = self.read(&key).await?;
        let mut flags = 0;
        if let Some((old, _)) = &current {
            let was = std::str::from_utf8(old)
                .ok()
                .and_then(|t| Zone::parse(&name.to_ascii(), t).ok())
                .map_or(0, |z| z.record_count());
            let now = zone.record_count();
            let removed = was.saturating_sub(now);
            if removed * 2 > was {
                if !confirm_bulk {
                    return Ok(SaveOutcome::NeedsBulkConfirm {
                        removed,
                        total: was,
                    });
                }
                flags |= FLAG_CONFIRM_BULK;
            }
        }
        self.put(
            &key,
            zone.to_text().into_bytes(),
            flags,
            expected_index,
            current,
        )
        .await
    }

    /// Save a zone with its serial bumped for `today`.
    pub async fn save_zone(
        &self,
        name: &Name,
        zone: Zone,
        expected_index: u64,
        confirm_bulk: bool,
        today: NaiveDate,
    ) -> Result<SaveOutcome, WriteError> {
        self.save_zone_inner(name, zone, expected_index, confirm_bulk, Some(today))
            .await
    }

    async fn save_overrides_inner(
        &self,
        o: &Overrides,
        expected_index: u64,
        confirm_empty: bool,
    ) -> Result<SaveOutcome, WriteError> {
        if let Some(out) = Self::blocking(Validator::overrides(o)) {
            return Ok(out);
        }
        let key = "overrides";
        let current = self.read(key).await?;
        let mut flags = 0;
        if o.is_empty() {
            let was = current
                .as_ref()
                .and_then(|(v, _)| std::str::from_utf8(v).ok())
                .and_then(|t| Overrides::parse(t).ok())
                .map_or(0, |old| old.entries.len());
            if was > 0 && !confirm_empty {
                return Ok(SaveOutcome::NeedsBulkConfirm {
                    removed: was,
                    total: was,
                });
            }
            flags |= FLAG_INTENTIONAL_EMPTY;
        }
        self.put(
            key,
            o.to_text().into_bytes(),
            flags,
            expected_index,
            current,
        )
        .await
    }

    pub async fn save_overrides(
        &self,
        o: &Overrides,
        expected_index: u64,
        confirm_empty: bool,
    ) -> Result<SaveOutcome, WriteError> {
        self.save_overrides_inner(o, expected_index, confirm_empty)
            .await
    }

    pub async fn save_shared(
        &self,
        s: &SharedConfig,
        expected_index: u64,
    ) -> Result<SaveOutcome, WriteError> {
        if let Some(out) = Self::blocking(Validator::shared(s)) {
            return Ok(out);
        }
        let key = "shared.hcl";
        let current = self.read(key).await?;
        self.put(key, s.to_hcl().into_bytes(), 0, expected_index, current)
            .await
    }

    /// Create a zone that does not exist yet, and clear any tombstone for it.
    pub async fn create_zone(&self, name: &Name, zone: Zone) -> Result<SaveOutcome, WriteError> {
        // The syncer skips a zone it cannot serve, so a bad name must never reach KV.
        if !Applier::is_valid_zone_name(&name.to_ascii()) {
            return Err(WriteError::Bad(format!(
                "`{name}` is not a valid zone name"
            )));
        }
        if let Some(out) = Self::blocking(Validator::zone(&zone)) {
            return Ok(out);
        }
        let label = Self::zone_label(name);
        let key = format!("zones/{label}");
        let ops = vec![
            TxnOp::Cas {
                key: self.full(&key),
                value: zone.to_text().into_bytes(),
                flags: 0,
                index: 0,
            },
            TxnOp::Delete {
                key: self.full(&format!("deleted/{label}")),
            },
        ];
        match self.commit(&key, 0, None, ops).await {
            Ok(Committed::Saved) => Ok(SaveOutcome::Saved {
                index: self.index_of(&key).await?,
            }),
            Ok(Committed::Conflict(current_index)) => Ok(SaveOutcome::Conflict { current_index }),
            Err(e) => Err(e),
        }
    }

    /// Delete a zone and write its tombstone and a history entry in one transaction.
    pub async fn delete_zone(
        &self,
        name: &Name,
        expected_index: u64,
    ) -> Result<SaveOutcome, WriteError> {
        let label = Self::zone_label(name);
        let key = format!("zones/{label}");
        let Some((old, index)) = self.read(&key).await? else {
            return Ok(SaveOutcome::Conflict { current_index: 0 });
        };
        if index != expected_index {
            return Ok(SaveOutcome::Conflict {
                current_index: index,
            });
        }
        let tomb = format!("deleted/{label}");
        let ops = vec![
            TxnOp::DeleteCas {
                key: self.full(&key),
                index: expected_index,
            },
            TxnOp::Set {
                key: self.full(&tomb),
                value: Self::unix_ms((self.clock)()).to_string().into_bytes(),
                flags: 0,
            },
        ];
        match self.commit(&key, expected_index, Some(old), ops).await? {
            Committed::Saved => Ok(SaveOutcome::Saved {
                index: self.index_of(&tomb).await?,
            }),
            Committed::Conflict(current_index) => Ok(SaveOutcome::Conflict { current_index }),
        }
    }

    /// Old values of `key`, newest first.
    pub async fn history(&self, key: &str) -> Result<Vec<HistoryEntry>, WriteError> {
        let mut out = Vec::new();
        for (ms, full) in self.history_keys(key).await? {
            let l = self.client.list(&full, None).await?;
            if let Some(e) = l.entries.into_iter().find(|e| e.key == full) {
                out.push(HistoryEntry {
                    at: UNIX_EPOCH + Duration::from_millis(ms),
                    value: e.value,
                });
            }
        }
        Ok(out)
    }

    /// Save the history entry made at `at` as the new value of `key`. It is validated like any
    /// save and gets its own history entry. A restore that removes most of a zone, or empties
    /// the overrides, carries the confirm flag: the operator chose that entry on purpose.
    pub async fn restore(
        &self,
        key: &str,
        at: SystemTime,
        expected_index: u64,
    ) -> Result<SaveOutcome, WriteError> {
        let hist = format!("history/{key}/{}", Self::unix_ms(at));
        let Some((value, _)) = self.read(&hist).await? else {
            return Err(WriteError::Bad(format!(
                "no history entry for {key} at that time"
            )));
        };
        let text = String::from_utf8(value)
            .map_err(|_| WriteError::Bad("history value is not UTF-8 text".into()))?;
        if let Some(label) = key.strip_prefix("zones/") {
            let name = Name::from_ascii(label).map_err(|e| WriteError::Bad(e.to_string()))?;
            let mut zone =
                Zone::parse(&name.to_ascii(), &text).map_err(|e| WriteError::Bad(e.to_string()))?;
            // The serial must rise past the live one, not past the old value's.
            if let Some((live, _)) = self.read(key).await?
                && let Some(live) = std::str::from_utf8(&live)
                    .ok()
                    .and_then(|t| Zone::parse(&name.to_ascii(), t).ok())
            {
                zone.soa.serial = zone.soa.serial.max(live.soa.serial);
            }
            let today = self.today();
            self.save_zone_inner(&name, zone, expected_index, true, Some(today))
                .await
        } else if key == "overrides" {
            let o = Overrides::parse(&text).map_err(|e| WriteError::Bad(e.to_string()))?;
            self.save_overrides_inner(&o, expected_index, true).await
        } else if key == "shared.hcl" {
            let s = SharedConfig::parse(&text).map_err(|e| WriteError::Bad(e.to_string()))?;
            self.save_shared(&s, expected_index).await
        } else {
            Err(WriteError::Bad(format!("cannot restore key {key}")))
        }
    }

    /// Remove tombstones older than 30 days.
    pub async fn prune_tombstones(&self, now: SystemTime) -> Result<(), WriteError> {
        let base = self.full("deleted/");
        let l = self.client.list(&base, None).await?;
        let cutoff = Self::unix_ms(now)
            .saturating_sub(u64::try_from(TOMBSTONE_LIFE.as_millis()).unwrap_or(u64::MAX));
        for e in l.entries {
            let ms = std::str::from_utf8(&e.value)
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok());
            if ms.is_some_and(|ms| ms < cutoff) {
                self.client.delete(&e.key).await?;
            }
        }
        Ok(())
    }
}
