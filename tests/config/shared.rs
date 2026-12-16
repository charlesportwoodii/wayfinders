use wayfinder::config::{CacheConfig, SharedConfig};
use wayfinder::errors::ConfigError;

const SAMPLE: &str = r#"
forward "lexa.example.test" {
  upstream {
    address  = "192.0.2.53:853"
    protocol = "tls"
    tls_name = "dns.example.test"
  }
}
forward "consul" {
  upstream {
    address = "127.0.0.1:8600"
  }
}
default {
  upstream {
    address  = "198.51.100.1:53"
    protocol = "udp"
  }
  upstream {
    address  = "198.51.100.2:53"
    protocol = "tcp"
  }
}
cache {
  max_ttl = 60
  size    = 1024
}
"#;

#[test]
fn shared_round_trips() {
    let a = SharedConfig::parse(SAMPLE).unwrap();
    assert_eq!(a.forwards.len(), 2);
    assert_eq!(
        a.forwards[0].upstreams[0].tls_name.as_deref(),
        Some("dns.example.test")
    );
    assert_eq!(a.default_upstreams.len(), 2);
    let b = SharedConfig::parse(&a.to_hcl()).unwrap();
    assert_eq!(a, b);
}

#[test]
fn shared_applies_cache_defaults() {
    let c = SharedConfig::parse("").unwrap();
    assert_eq!(
        c.cache,
        CacheConfig {
            max_ttl: 120,
            size: 32_768
        }
    );
    assert_eq!(SharedConfig::parse(&c.to_hcl()).unwrap(), c);
}

#[test]
fn shared_rejects_bad_protocol() {
    let r = SharedConfig::parse(
        r#"
default {
  upstream {
    address  = "198.51.100.1:53"
    protocol = "quic"
  }
}
"#,
    );
    match r {
        Err(ConfigError::Invalid(m)) => assert!(m.contains("quic"), "{m}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
}
