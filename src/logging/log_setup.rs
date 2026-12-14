use curia::{ConsoleSink, Dispatcher, Filter, Level, Logger, Threshold, TracingBridge};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::config::LogConfig;
use crate::logging::LineFormatter;

const INFO: &str = "info,hyper=warn,h2=warn,rustls=warn,hickory_proto=warn,hickory_server=warn,hickory_resolver=warn";
const DEBUG: &str = "debug,hyper=info,h2=info,rustls=info";

/// Installs the process logger: curia with one console sink, and a bridge for `tracing` events.
pub struct LogSetup;

impl LogSetup {
    /// Install the logger. A second call leaves the first logger in place.
    pub fn install(log: &LogConfig) {
        let rust_log = std::env::var("RUST_LOG").ok();
        let directives = Self::directives(&log.level, rust_log.as_deref());
        let filter = Filter::from_directives(&directives);

        let sink = ConsoleSink::new(Level::Trace, LineFormatter::formatter());
        let dispatcher = Dispatcher::new(vec![sink]).with_filter(filter.clone());

        // A second install finds the logger claimed and must not touch the tracing registry.
        if Logger::install(Box::new(dispatcher)).is_ok() {
            let _ = tracing_subscriber::registry()
                .with(TracingBridge::to_global().with_filter(filter))
                .try_init();
        }

        if !Self::is_valid_level(&log.level) {
            curia::warn!("log level is not valid, using info", { "level": log.level.clone() });
        }
    }

    /// The filter directives for a configured level. `rust_log` wins when set. A level that is
    /// not valid gives the `info` set.
    pub fn directives(level: &str, rust_log: Option<&str>) -> String {
        if let Some(rust_log) = rust_log {
            return rust_log.to_string();
        }
        match level.trim().to_ascii_lowercase().as_str() {
            "info" => INFO.to_string(),
            "debug" => DEBUG.to_string(),
            "trace" => "trace".to_string(),
            "warn" => "warn".to_string(),
            "error" => "error".to_string(),
            "off" => "off".to_string(),
            _ if Self::is_valid_level(level) => level.to_string(),
            _ => INFO.to_string(),
        }
    }

    /// True when `level` is a level name or a comma list of `level` and `target=level` entries.
    pub fn is_valid_level(level: &str) -> bool {
        let mut entries = level
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .peekable();
        if entries.peek().is_none() {
            return false;
        }
        entries.all(|entry| {
            let name = entry.split_once('=').map_or(entry, |(_, name)| name);
            Threshold::parse(name).is_some()
        })
    }
}
