use std::sync::Arc;

use curia::LogEvent;

/// Renders one log event as a single plain line. The service manager adds the time stamp.
pub struct LineFormatter;

impl LineFormatter {
    /// `LEVEL target: message key=value ...`, with no time and no colour.
    pub fn line(event: &LogEvent) -> String {
        let mut line = format!(
            "{} {}: {}",
            event.level.as_str().to_uppercase(),
            event.target,
            event.message
        );

        for (key, value) in event.fields.as_map() {
            let rendered = match value {
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            line.push_str(&format!(" {key}={rendered}"));
        }

        line
    }

    /// The formatter in the shape a curia sink takes.
    pub fn formatter() -> curia::LineFormatter {
        Arc::new(|event: &LogEvent| Self::line(event))
    }
}
