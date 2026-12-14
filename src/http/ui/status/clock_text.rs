use std::time::{SystemTime, UNIX_EPOCH};

pub struct ClockText;

impl ClockText {
    /// Milliseconds since the epoch.
    pub fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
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
