use wayfinder::config::LogConfig;
use wayfinder::logging::LogSetup;

const INFO: &str = "info,hyper=warn,h2=warn,rustls=warn,hickory_proto=warn,hickory_server=warn,hickory_resolver=warn";

#[test]
fn directives_quiet_libraries_at_info() {
    assert_eq!(LogSetup::directives("info", None), INFO);
}

#[test]
fn directives_debug_keeps_libraries_at_info() {
    assert_eq!(
        LogSetup::directives("debug", None),
        "debug,hyper=info,h2=info,rustls=info"
    );
}

#[test]
fn directives_trace_is_everything() {
    assert_eq!(LogSetup::directives("trace", None), "trace");
}

#[test]
fn directives_warn_and_error_are_bare() {
    assert_eq!(LogSetup::directives("warn", None), "warn");
    assert_eq!(LogSetup::directives("error", None), "error");
}

#[test]
fn rust_log_wins() {
    assert_eq!(LogSetup::directives("info", Some("debug")), "debug");
}

#[test]
fn invalid_level_falls_back_to_info() {
    assert!(!LogSetup::is_valid_level("loud"));
    assert_eq!(LogSetup::directives("loud", None), INFO);
}

#[test]
fn install_twice_is_harmless() {
    let log = LogConfig {
        level: "info".to_string(),
        query_log: false,
    };
    LogSetup::install(&log);
    LogSetup::install(&log);
}
