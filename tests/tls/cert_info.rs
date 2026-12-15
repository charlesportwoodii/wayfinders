use std::time::{Duration, SystemTime};

use rcgen::{CertificateParams, KeyPair};
use wayfinder::tls::CertInfo;

#[test]
fn cert_info_reads_names_and_validity() {
    let mut params = CertificateParams::new(vec![
        "dns.example.test".to_string(),
        "Alt.example.test".to_string(),
    ])
    .unwrap();
    params.not_before = rcgen::date_time_ymd(2026, 1, 1);
    params.not_after = rcgen::date_time_ymd(2026, 4, 1);
    let key = KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();

    let info = CertInfo::parse(cert.pem().as_bytes()).unwrap();
    assert_eq!(info.names, vec!["alt.example.test", "dns.example.test"]);
    // 2026-01-01T00:00:00Z and 2026-04-01T00:00:00Z
    let at = |secs: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
    assert_eq!(info.not_before, at(1_767_225_600));
    assert_eq!(info.not_after, at(1_775_001_600));
}

#[test]
fn cert_info_rejects_garbage() {
    assert!(CertInfo::parse(b"not a pem").is_err());
}
