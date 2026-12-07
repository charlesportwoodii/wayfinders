use std::net::SocketAddr;

use hcl::{Block, Body};
use hickory_proto::rr::Name;

use super::{ConfigError, opt_str, opt_u64, parse_body, req_str, single_block};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Udp,
    Tcp,
    Tls,
}

impl Protocol {
    fn as_str(self) -> &'static str {
        match self {
            Self::Udp => "udp",
            Self::Tcp => "tcp",
            Self::Tls => "tls",
        }
    }

    fn parse(s: &str) -> Result<Self, ConfigError> {
        match s {
            "udp" => Ok(Self::Udp),
            "tcp" => Ok(Self::Tcp),
            "tls" => Ok(Self::Tls),
            other => Err(ConfigError::Invalid(format!(
                "unknown upstream protocol `{other}` (use udp, tcp, tls)"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    pub addr: SocketAddr,
    pub protocol: Protocol,
    pub tls_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardZone {
    pub name: Name,
    pub upstreams: Vec<Upstream>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheConfig {
    pub max_ttl: u32,
    pub size: usize,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            max_ttl: 30,
            size: 4096,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedConfig {
    pub forwards: Vec<ForwardZone>,
    pub default_upstreams: Vec<Upstream>,
    pub cache: CacheConfig,
}

fn parse_upstreams(body: &Body) -> Result<Vec<Upstream>, ConfigError> {
    body.blocks()
        .filter(|b| b.identifier() == "upstream")
        .map(|b| {
            let b = b.body();
            let addr = req_str(b, "address")?;
            let addr = addr
                .parse::<SocketAddr>()
                .map_err(|e| ConfigError::Invalid(format!("upstream address `{addr}`: {e}")))?;
            let protocol = match opt_str(b, "protocol")? {
                Some(p) => Protocol::parse(&p)?,
                None => Protocol::Udp,
            };
            Ok(Upstream {
                addr,
                protocol,
                tls_name: opt_str(b, "tls_name")?,
            })
        })
        .collect()
}

fn upstream_block(u: &Upstream) -> Block {
    let mut b = Block::builder("upstream")
        .add_attribute(("address", u.addr.to_string()))
        .add_attribute(("protocol", u.protocol.as_str()));
    if let Some(n) = &u.tls_name {
        b = b.add_attribute(("tls_name", n.as_str()));
    }
    b.build()
}

impl SharedConfig {
    pub fn parse(text: &str) -> Result<SharedConfig, ConfigError> {
        let body = parse_body(text)?;

        let mut forwards = Vec::new();
        for block in body.blocks().filter(|b| b.identifier() == "forward") {
            let label = match block.labels() {
                [l] => l.as_str(),
                _ => {
                    return Err(ConfigError::Invalid(
                        "`forward` needs exactly one label, for example forward \"lexa\"".into(),
                    ));
                }
            };
            let name = Name::from_ascii(label)
                .map_err(|e| ConfigError::Invalid(format!("zone name `{label}`: {e}")))?;
            forwards.push(ForwardZone {
                name,
                upstreams: parse_upstreams(block.body())?,
            });
        }

        let default_upstreams = match single_block(&body, "default")? {
            Some(b) => parse_upstreams(b)?,
            None => Vec::new(),
        };

        let defaults = CacheConfig::default();
        let cache = match single_block(&body, "cache")? {
            Some(b) => CacheConfig {
                max_ttl: match opt_u64(b, "max_ttl")? {
                    Some(v) => u32::try_from(v)
                        .map_err(|_| ConfigError::Invalid("`max_ttl` is too large".into()))?,
                    None => defaults.max_ttl,
                },
                size: match opt_u64(b, "size")? {
                    Some(v) => usize::try_from(v)
                        .map_err(|_| ConfigError::Invalid("`size` is too large".into()))?,
                    None => defaults.size,
                },
            },
            None => defaults,
        };

        Ok(SharedConfig {
            forwards,
            default_upstreams,
            cache,
        })
    }

    pub fn to_hcl(&self) -> String {
        let mut body = Body::builder();
        for z in &self.forwards {
            let mut b = Block::builder("forward").add_label(z.name.to_ascii());
            for u in &z.upstreams {
                b = b.add_block(upstream_block(u));
            }
            body = body.add_block(b.build());
        }
        let mut d = Block::builder("default");
        for u in &self.default_upstreams {
            d = d.add_block(upstream_block(u));
        }
        body = body.add_block(d.build());
        body = body.add_block(
            Block::builder("cache")
                .add_attribute(("max_ttl", u64::from(self.cache.max_ttl)))
                .add_attribute(("size", self.cache.size as u64))
                .build(),
        );
        hcl::to_string(&body.build()).expect("a Body always serializes to HCL")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                max_ttl: 30,
                size: 4096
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
}
