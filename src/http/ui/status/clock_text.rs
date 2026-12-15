use std::time::{SystemTime, UNIX_EPOCH};

pub struct ClockText;

impl ClockText {
    /// Milliseconds since the epoch.
    pub fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    }

    /// A UTC date as `2026-04-01`.
    pub fn day(t: SystemTime) -> String {
        use chrono::Datelike;
        let secs = t
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        match chrono::DateTime::from_timestamp(secs, 0) {
            Some(d) => format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day()),
            None => "Unknown".into(),
        }
    }

    /// An age in milliseconds as `12 s ago`, `3 min ago`, `2 h ago` or `1 d ago`.
    pub fn ago(ms: u64) -> String {
        let s = ms / 1000;
        match s {
            0..=59 => format!("{s} s ago"),
            60..=3599 => format!("{} min ago", s / 60),
            3600..=86_399 => format!("{} h ago", s / 3600),
            _ => format!("{} d ago", s / 86_400),
        }
    }
}
