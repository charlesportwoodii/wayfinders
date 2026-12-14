use chrono::DateTime;
use curia::{Fields, Level, LogEvent};
use wayfinder::logging::LineFormatter;

#[test]
fn line_puts_fields_after_message() {
    let mut fields = Fields::new();
    fields.insert("upstream", "192.0.2.1:53");
    let event = LogEvent {
        level: Level::Warn,
        target: "wayfinder::dns".to_string(),
        message: "upstream failed".to_string(),
        fields,
        timestamp: DateTime::UNIX_EPOCH,
        file: None,
        line: None,
    };

    assert_eq!(
        LineFormatter::line(&event),
        "WARN wayfinder::dns: upstream failed upstream=192.0.2.1:53"
    );
}
