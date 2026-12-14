use std::time::{SystemTime, UNIX_EPOCH};

use chrono::NaiveDate;

pub struct VersionTime;

impl VersionTime {
    /// `2026-12-06 13:41:07 UTC`
    pub fn text(t: SystemTime) -> String {
        let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let days = i32::try_from(secs / 86_400).unwrap_or(0);
        let date = NaiveDate::from_num_days_from_ce_opt(719_163 + days).unwrap_or_default();
        let rest = secs % 86_400;
        format!(
            "{date} {:02}:{:02}:{:02} UTC",
            rest / 3600,
            rest % 3600 / 60,
            rest % 60
        )
    }

    /// Milliseconds since the epoch: what the links and the restore form carry.
    pub fn millis(t: SystemTime) -> u64 {
        t.duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    }
}
