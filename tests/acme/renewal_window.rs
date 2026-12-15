use std::time::{Duration, SystemTime};

use wayfinder::acme::RenewalWindow;
use wayfinder::tls::CertInfo;

const DAY: Duration = Duration::from_secs(86_400);

fn start() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_225_600)
}

fn ninety_days(names: &[&str]) -> CertInfo {
    CertInfo {
        names: names.iter().map(|n| n.to_string()).collect(),
        not_before: start(),
        not_after: start() + DAY * 90,
    }
}

#[test]
fn due_when_absent() {
    assert!(RenewalWindow::is_due(None, start()));
}

#[test]
fn due_when_less_than_a_third_left() {
    let info = ninety_days(&["dns.example.test"]);
    assert!(!RenewalWindow::is_due(Some(&info), start()));
    assert!(!RenewalWindow::is_due(Some(&info), start() + DAY * 59));
    assert!(RenewalWindow::is_due(Some(&info), start() + DAY * 61));
}

#[test]
fn due_when_expired() {
    let info = ninety_days(&["dns.example.test"]);
    assert!(RenewalWindow::is_due(Some(&info), start() + DAY * 91));
}

#[test]
fn covers_ignores_order_and_case() {
    let info = ninety_days(&["alt.example.test", "dns.example.test"]);
    let want = vec![
        "DNS.example.test".to_string(),
        "alt.example.test".to_string(),
    ];
    assert!(RenewalWindow::covers(&info, &want));
}

#[test]
fn covers_false_on_extra_or_missing_name() {
    let info = ninety_days(&["alt.example.test", "dns.example.test"]);
    assert!(!RenewalWindow::covers(
        &info,
        &["dns.example.test".to_string()]
    ));
    let more = vec![
        "alt.example.test".to_string(),
        "dns.example.test".to_string(),
        "new.example.test".to_string(),
    ];
    assert!(!RenewalWindow::covers(&info, &more));
}
