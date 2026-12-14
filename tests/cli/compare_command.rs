use crate::support;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use support::dns_fixtures::{a_record, closed_udp_port};
use support::fake_dns::FakeDns;
use support::test_dir::TestDir;

fn run_cli(
    file: PathBuf,
    a: SocketAddr,
    b: SocketAddr,
) -> tokio::task::JoinHandle<std::process::Output> {
    let exe = env!("CARGO_BIN_EXE_wayfinder");
    tokio::task::spawn_blocking(move || {
        std::process::Command::new(exe)
            .args([
                "compare",
                "--a",
                &a.to_string(),
                "--b",
                &b.to_string(),
                "--names",
            ])
            .arg(file)
            .output()
            .unwrap()
    })
}

#[tokio::test]
async fn compare_exit_code_follows_differences() {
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
    let only_same = dir.0.join("same.txt");
    std::fs::write(&only_same, "same.example.test\n").unwrap();

    // Binary: exit 1 and the difference on stdout; exit 0 and nothing when equal.
    let out = run_cli(names, a.addr(), b.addr()).await.unwrap();
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("diff.example.test."), "{text}");
    assert!(!text.contains("same.example.test."), "{text}");

    let out = run_cli(only_same, a.addr(), b.addr()).await.unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
}

#[tokio::test]
async fn compare_exits_1_when_both_servers_are_down() {
    let (a, b) = (closed_udp_port(), closed_udp_port());
    let dir = TestDir::new();
    let names = dir.0.join("names.txt");
    std::fs::write(&names, "x.example.test\n").unwrap();
    let out = run_cli(names, a, b).await.unwrap();
    assert_eq!(out.status.code(), Some(1));
}
