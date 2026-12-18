use std::fs;

/// Memory and CPU use of this process, from `/proc/self` (Linux only).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProcessStats {
    pub rss_bytes: u64,
    pub cpu_seconds: f64,
}

impl ProcessStats {
    /// Clock ticks per second of `/proc/self/stat` on Linux.
    const TICKS: f64 = 100.0;

    /// The current figures, or `None` where `/proc/self` is not there.
    pub fn read() -> Option<ProcessStats> {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        let stat = fs::read_to_string("/proc/self/stat").ok()?;
        Some(ProcessStats {
            rss_bytes: Self::rss(&status)?,
            cpu_seconds: Self::cpu(&stat)?,
        })
    }

    /// `VmRSS` of `/proc/self/status`, in bytes.
    pub fn rss(status: &str) -> Option<u64> {
        let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
        let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    }

    /// User plus system time of `/proc/self/stat`, in seconds. The command name in field 2
    /// may hold spaces, so fields are counted after its closing parenthesis.
    pub fn cpu(stat: &str) -> Option<f64> {
        let rest = &stat[stat.rfind(')')? + 1..];
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let utime: f64 = fields.get(11)?.parse().ok()?;
        let stime: f64 = fields.get(12)?.parse().ok()?;
        Some((utime + stime) / Self::TICKS)
    }
}
