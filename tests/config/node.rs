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

const BASE: &str = r#"
    node_name = "n1"
    auth {
      username = "u"
      password_hash = "h"
    }
"#;

fn with(extra: &str) -> Result<NodeConfig, ConfigError> {
    NodeConfig::parse(&format!("{BASE}\n{extra}"))
}

fn invalid_text(r: Result<NodeConfig, ConfigError>) -> String {
    match r {
        Err(ConfigError::Invalid(m)) => m,
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn acme_block_parses() {
    let cfg = with(
        r#"
        acme {
          domains   = ["dns.example.test", "alt.example.test"]
          email     = "admin@example.test"
          directory = "https://acme.example.test/directory"
          cloudflare {
            api_token = "token-1"
          }
        }
        "#,
    )
    .unwrap();
    let acme = cfg.acme.unwrap();
    assert_eq!(acme.domains, vec!["dns.example.test", "alt.example.test"]);
    assert_eq!(acme.email, "admin@example.test");
    assert_eq!(
        acme.directory.as_str(),
        "https://acme.example.test/directory"
    );
    assert_eq!(acme.cloudflare.api_token, "token-1");

    let cfg = with(
        r#"
        acme {
          domains = ["dns.example.test"]
          email   = "admin@example.test"
          cloudflare {
            api_token = "token-1"
          }
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        cfg.acme.unwrap().directory.as_str(),
        "https://acme-v02.api.letsencrypt.org/directory"
    );
}

#[test]
fn acme_requires_domains_email_and_token() {
    let no_domains = r#"
        acme {
          email = "admin@example.test"
          cloudflare {
            api_token = "t"
          }
        }"#;
    assert!(invalid_text(with(no_domains)).contains("domains"));
    let empty_domains = r#"
        acme {
          domains = []
          email   = "admin@example.test"
          cloudflare {
            api_token = "t"
          }
        }"#;
    assert!(invalid_text(with(empty_domains)).contains("domains"));
    let no_email = r#"
        acme {
          domains = ["dns.example.test"]
          cloudflare {
            api_token = "t"
          }
        }"#;
    assert!(invalid_text(with(no_email)).contains("email"));
    let no_cloudflare = r#"
        acme {
          domains = ["dns.example.test"]
          email   = "admin@example.test"
        }"#;
    assert!(invalid_text(with(no_cloudflare)).contains("cloudflare"));
    let no_token = r#"
        acme {
          domains = ["dns.example.test"]
          email   = "admin@example.test"
          cloudflare {
          }
        }"#;
    assert!(invalid_text(with(no_token)).contains("api_token"));
}

#[test]
fn tls_block_is_rejected() {
    let m = invalid_text(with(
        r#"
        tls {
          cert = "/c.crt"
          key  = "/c.key"
        }"#,
    ));
    assert!(m.contains("unknown block `tls`"), "{m}");
}

#[test]
fn acme_block_is_optional() {
    assert!(with("").unwrap().acme.is_none());
}
