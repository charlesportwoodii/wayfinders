use chrono::{Datelike, NaiveDate};

/// Serials below this are plain counters, not `YYYYMMDDnn` dates.
const DATE_STYLE_MIN: u32 = 1_000_000_000;

pub struct SoaSerial;

impl SoaSerial {
    /// Next SOA serial. Date-style serials move to `YYYYMMDD00` on a new day and
    /// add one on the same day. Counter-style serials add one.
    pub fn next(current: u32, today: NaiveDate) -> u32 {
        if current < DATE_STYLE_MIN {
            return current.wrapping_add(1);
        }
        let day =
            u32::try_from(today.year()).unwrap_or(0) * 10_000 + today.month() * 100 + today.day();
        let base = day.saturating_mul(100);
        if current < base {
            base
        } else {
            current.wrapping_add(1)
        }
    }
}
