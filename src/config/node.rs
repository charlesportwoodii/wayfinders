use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use url::Url;

use super::{ConfigError, deny_unknown, opt_bool, opt_str, parse_body, req_str, single_block};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenerKind {
    Udp,
    Tcp,
    Dot,
    Doq,
    DohH3,
    Https,
}

impl ListenerKind {
    fn from_label(s: &str) -> Result<Self, ConfigError> {
        Ok(match s {
            "udp" => Self::Udp,
            "tcp" => Self::Tcp,
            "dot" => Self::Dot,
            "doq" => Self::Doq,
            "doh3" => Self::DohH3,
            "https" => Self::Https,
            other => {
                return Err(ConfigError::Invalid(format!(
                    "unknown listener kind `{other}` (use udp, tcp, dot, doq, doh3, https)"
                )));
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenerConfig {
    pub addr: SocketAddr,
    pub kind: ListenerKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsPaths {
    pub cert: PathBuf,
    pub key: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthConfig {
    pub username: String,
    pub password_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsulConfig {
    pub address: Url,
    pub token: Option<String>,
    pub prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogConfig {
    pub level: String,
    pub query_log: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeConfig {
    pub node_name: String,
    pub listeners: Vec<ListenerConfig>,
    pub tls: TlsPaths,
    pub auth: AuthConfig,
    pub consul: ConsulConfig,
    pub data_dir: PathBuf,
    pub log: LogConfig,
}

impl NodeConfig {
    pub fn load(path: &Path) -> Result<NodeConfig, ConfigError> {
        let text = std::fs::read_to_string(path)?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<NodeConfig, ConfigError> {
        let body = parse_body(text)?;
        deny_unknown(
            &body,
            "node config",
            &["node_name", "data_dir"],
            &["listener", "tls", "auth", "consul", "log"],
        )?;

        let mut listeners = Vec::new();
        for block in body.blocks().filter(|b| b.identifier() == "listener") {
            let label = match block.labels() {
                [l] => l.as_str(),
                _ => {
                    return Err(ConfigError::Invalid(
                        "`listener` needs exactly one label, for example listener \"udp\"".into(),
                    ));
                }
            };
            deny_unknown(block.body(), "listener", &["addr"], &[])?;
            let kind = ListenerKind::from_label(label)?;
            let addr = req_str(block.body(), "addr")?;
            let addr = addr
                .parse::<SocketAddr>()
                .map_err(|e| ConfigError::Invalid(format!("listener addr `{addr}`: {e}")))?;
            listeners.push(ListenerConfig { addr, kind });
        }

        let tls = single_block(&body, "tls")?
            .ok_or_else(|| ConfigError::Invalid("`tls` block is required".into()))?;
        deny_unknown(tls, "tls", &["cert", "key"], &[])?;
        let tls = TlsPaths {
            cert: req_str(tls, "cert")?.into(),
            key: req_str(tls, "key")?.into(),
        };

        let auth = single_block(&body, "auth")?
            .ok_or_else(|| ConfigError::Invalid("`auth` block is required".into()))?;
        deny_unknown(auth, "auth", &["username", "password_hash"], &[])?;
        let auth = AuthConfig {
            username: req_str(auth, "username")?,
            password_hash: req_str(auth, "password_hash")?,
        };

        let consul_body = single_block(&body, "consul")?;
        let consul = match consul_body {
            Some(b) => {
                deny_unknown(b, "consul", &["address", "token", "prefix"], &[])?;
                let address = opt_str(b, "address")?.unwrap_or_else(|| DEFAULT_CONSUL.into());
                ConsulConfig {
                    address: parse_url(&address)?,
                    token: opt_str(b, "token")?,
                    prefix: opt_str(b, "prefix")?.unwrap_or_else(|| DEFAULT_PREFIX.into()),
                }
            }
            None => ConsulConfig {
                address: parse_url(DEFAULT_CONSUL)?,
                token: None,
                prefix: DEFAULT_PREFIX.into(),
            },
        };

        let log = match single_block(&body, "log")? {
            Some(b) => {
                deny_unknown(b, "log", &["level", "query_log"], &[])?;
                LogConfig {
                    level: opt_str(b, "level")?.unwrap_or_else(|| "info".into()),
                    query_log: opt_bool(b, "query_log")?.unwrap_or(false),
                }
            }
            None => LogConfig {
                level: "info".into(),
                query_log: false,
            },
        };

        Ok(NodeConfig {
            node_name: req_str(&body, "node_name")?,
            listeners,
            tls,
            auth,
            consul,
            data_dir: opt_str(&body, "data_dir")?
                .unwrap_or_else(|| "/var/lib/wayfinder".into())
                .into(),
            log,
        })
    }
}

const DEFAULT_CONSUL: &str = "http://127.0.0.1:8500";
const DEFAULT_PREFIX: &str = "wayfinder/";

fn parse_url(s: &str) -> Result<Url, ConfigError> {
    Url::parse(s).map_err(|e| ConfigError::Invalid(format!("consul address `{s}`: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
