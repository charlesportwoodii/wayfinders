use crate::support;

use std::net::Ipv4Addr;

use hickory_proto::rr::RecordType;
use support::dns_fixtures::{a_record, closed_udp_port};
use support::fake_dns::FakeDns;
use support::test_dir::TestDir;
use wayfinder::compare::{Comparer, NameList};

#[tokio::test]
async fn compare_reports_difference() {
    let a = FakeDns::start(vec![
        a_record("same.example.test.", Ipv4Addr::new(192, 0, 2, 1)),
        a_record("diff.example.test.", Ipv4Addr::new(192, 0, 2, 2)),
    ])
    .await;
    let b = FakeDns::start(vec![
        a_record("same.example.test.", Ipv4Addr::new(192, 0, 2, 1)),
        a_record("diff.example.test.", Ipv4Addr::new(192, 0, 2, 3)),
    ])
    .await;

    let dir = TestDir::new();
    let names = dir.0.join("names.txt");
    std::fs::write(
        &names,
        "# a comment\nsame.example.test\n\ndiff.example.test.\n",
    )
    .unwrap();

    // Library: one difference, for the right name and type.
    let list = NameList::read(&names).unwrap();
    assert_eq!(list, ["same.example.test.", "diff.example.test."]);
    let report = Comparer::compare(a.addr(), b.addr(), &list).await;
    assert!(report.failures.is_empty(), "{report:?}");
    let diffs = report.diffs;
    assert_eq!(diffs.len(), 1, "{diffs:?}");
    assert_eq!(diffs[0].name, "diff.example.test.");
    assert_eq!(diffs[0].rtype, RecordType::A);
    assert!(diffs[0].a.iter().any(|l| l.contains("192.0.2.2")));
    assert!(diffs[0].b.iter().any(|l| l.contains("192.0.2.3")));
}

#[tokio::test]
async fn compare_fails_when_both_servers_are_down() {
    let (a, b) = (closed_udp_port(), closed_udp_port());
    let report = Comparer::compare(a, b, &["x.example.test.".to_string()]).await;
    assert!(
        report.diffs.is_empty(),
        "equal errors must not look like equal answers"
    );
    assert!(!report.is_clean());
    assert_eq!(
        report.failures.len(),
        10,
        "5 types on 2 servers: {report:?}"
    );
}
