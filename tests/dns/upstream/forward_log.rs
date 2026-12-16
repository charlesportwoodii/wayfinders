use std::time::Duration;

use wayfinder::dns::ForwardLog;

const MSG: &str = "forward failed";

#[tokio::test(start_paused = true)]
async fn first_line_is_admitted() {
    let log = ForwardLog::new(ForwardLog::LOG_EVERY);
    assert_eq!(ForwardLog::LOG_EVERY, Duration::from_secs(1));
    assert_eq!(log.admit(MSG, "default"), Some(0));
}

#[tokio::test(start_paused = true)]
async fn repeat_within_window_is_held() {
    let log = ForwardLog::new(ForwardLog::LOG_EVERY);
    assert_eq!(log.admit(MSG, "default"), Some(0));
    tokio::time::advance(Duration::from_millis(400)).await;
    assert_eq!(log.admit(MSG, "default"), None);
    tokio::time::advance(Duration::from_millis(400)).await;
    assert_eq!(log.admit(MSG, "default"), None);
}

#[tokio::test(start_paused = true)]
async fn next_line_reports_suppressed() {
    let log = ForwardLog::new(ForwardLog::LOG_EVERY);
    log.admit(MSG, "default");
    log.admit(MSG, "default");
    log.admit(MSG, "default");
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(log.admit(MSG, "default"), Some(2));
    assert_eq!(log.admit(MSG, "default"), None);
}

#[tokio::test(start_paused = true)]
async fn pools_are_limited_apart() {
    let log = ForwardLog::new(ForwardLog::LOG_EVERY);
    assert_eq!(log.admit(MSG, "default"), Some(0));
    assert_eq!(log.admit(MSG, "lab."), Some(0));
    assert_eq!(log.admit("forward slow", "default"), Some(0));
    assert_eq!(log.admit(MSG, "lab."), None);
}
