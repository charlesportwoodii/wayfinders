use std::path::{Path, PathBuf};

use wayfinder::config::{ListenerKind, LogConfig, NodeConfig};
use wayfinder::errors::ConfigError;

#[test]
fn node_parses_full_example() {
    let cfg = NodeConfig::load(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/node.hcl"
    )))
    .unwrap();
    assert_eq!(cfg.listeners.len(), 6);
    // A wildcard v4 and a wildcard v6 bind on one port clash on Linux (dual-stack).
    let udp = |k: &ListenerKind| {
        matches!(
            k,
            ListenerKind::Udp | ListenerKind::Doq | ListenerKind::DohH3
        )
    };
    for (i, a) in cfg.listeners.iter().enumerate() {
        for b in &cfg.listeners[i + 1..] {
            assert!(
                !(udp(&a.kind) == udp(&b.kind) && a.addr.port() == b.addr.port()),
                "{a:?} and {b:?} share a transport and port"
            );
        }
    }
    for kind in [
        ListenerKind::Udp,
        ListenerKind::Tcp,
        ListenerKind::Dot,
        ListenerKind::Doq,
        ListenerKind::DohH3,
        ListenerKind::Https,
    ] {
        assert!(
            cfg.listeners.iter().any(|l| l.kind == kind),
            "missing {kind:?}"
        );
    }
    assert_eq!(cfg.consul.prefix, "wayfinder/");
    assert_eq!(cfg.auth.username, "admin");
    assert_eq!(cfg.node_name, "node-a.example.test");
}

#[test]
fn node_defaults_apply() {
    let cfg = NodeConfig::parse(
        r#"
        node_name = "n1"
        tls {
          cert = "/c.crt"
          key = "/c.key"
        }
        auth {
          username = "u"
          password_hash = "h"
        }
        "#,
    )
    .unwrap();
    assert!(cfg.listeners.is_empty());
    assert_eq!(cfg.consul.address.as_str(), "http://127.0.0.1:8500/");
    assert_eq!(cfg.consul.token, None);
    assert_eq!(cfg.consul.prefix, "wayfinder/");
    assert_eq!(cfg.data_dir, PathBuf::from("/var/lib/wayfinder"));
    assert_eq!(
        cfg.log,
        LogConfig {
            level: "info".into(),
            query_log: false
        }
    );
}

#[test]
fn node_rejects_unknown_key() {
    let r = NodeConfig::parse(
        r#"
        node_name = "n1"
        listen_adress = "0.0.0.0:53"
        tls {
          cert = "/c.crt"
          key = "/c.key"
        }
        auth {
          username = "u"
          password_hash = "h"
        }
        "#,
    );
    match r {
        Err(ConfigError::Invalid(m)) => assert!(m.contains("listen_adress"), "{m}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
}
