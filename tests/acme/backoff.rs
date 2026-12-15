use std::time::{Duration, SystemTime};

use wayfinder::acme::{AcmeTiming, Backoff};

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_225_600)
}

fn ms(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[test]
fn backoff_doubles_from_start_to_max() {
    let timing = AcmeTiming::default();
    let minutes = [15, 30, 60, 120, 240, 360, 360];
    let mut prev: Option<Backoff> = None;
    for (n, m) in minutes.iter().enumerate() {
        let b = Backoff::after_failure(
            prev.as_ref(),
            now(),
            &timing,
            "boom".into(),
            "node-a".into(),
        );
        assert_eq!(b.failures, n as u32 + 1);
        assert_eq!(b.next_at_ms - ms(now()), m * 60_000, "failure {}", n + 1);
        assert_eq!(b.last_error, "boom");
        assert_eq!(b.node, "node-a");
        prev = Some(b);
    }
}

#[test]
fn backoff_allows_only_after_next_at() {
    let timing = AcmeTiming::default();
    let b = Backoff::after_failure(None, now(), &timing, "boom".into(), "node-a".into());
    assert!(!b.allows(now()));
    assert!(!b.allows(now() + Duration::from_secs(14 * 60)));
    assert!(b.allows(now() + Duration::from_secs(15 * 60)));
}
