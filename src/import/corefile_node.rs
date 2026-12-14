use crate::config::{Protocol, Upstream};
use crate::errors::ImportError;
use std::net::{IpAddr, SocketAddr};

/// One Corefile line group: the words of the line and, when it opens `{`, the lines inside.
#[derive(Debug, Default)]
pub(super) struct CorefileNode {
    pub(super) words: Vec<String>,
    pub(super) children: Vec<CorefileNode>,
    pub(super) has_block: bool,
}

impl CorefileNode {
    /// The top-level nodes of Corefile text.
    pub(super) fn parse_all(text: &str) -> Result<Vec<CorefileNode>, ImportError> {
        let mut stack = vec![CorefileNode::default()];
        for (i, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("");
            let spaced = line.replace('{', " { ").replace('}', " } ");
            let mut words: Vec<String> = spaced.split_whitespace().map(String::from).collect();
            if words.is_empty() {
                continue;
            }
            if words[0] == "}" {
                if stack.len() < 2 {
                    return Err(ImportError::Syntax(format!(
                        "line {}: unexpected `}}`",
                        i + 1
                    )));
                }
                let done = stack.pop().expect("stack has two or more nodes");
                stack.last_mut().expect("root stays").children.push(done);
                continue;
            }
            let opens = words.last().is_some_and(|w| w == "{");
            if opens {
                words.pop();
            }
            let node = CorefileNode {
                words,
                children: Vec::new(),
                has_block: opens,
            };
            if opens {
                stack.push(node);
            } else {
                stack.last_mut().expect("root stays").children.push(node);
            }
        }
        if stack.len() != 1 {
            return Err(ImportError::Syntax("a `{` is never closed".into()));
        }
        Ok(stack.pop().expect("root").children)
    }

    /// The first word, when the node has one.
    pub(super) fn plugin(&self) -> Option<&str> {
        self.words.first().map(String::as_str)
    }

    /// The upstreams named by a `forward` node, or the first problem found.
    pub(super) fn forward_upstreams(&self) -> Result<Vec<Upstream>, String> {
        let tls_name = self
            .children
            .iter()
            .find(|c| c.words.first().is_some_and(|w| w == "tls_servername"))
            .and_then(|c| c.words.get(1))
            .map(String::as_str);
        self.words
            .iter()
            .skip(2)
            .map(|w| Self::parse_upstream(w, tls_name))
            .collect()
    }

    /// A block that only relays to a local address.
    pub(super) fn is_relay(&self) -> bool {
        let mut forwards = self
            .children
            .iter()
            .filter(|c| c.words.first().is_some_and(|w| w == "forward"))
            .peekable();
        let only_forwards = !self
            .children
            .iter()
            .any(|c| matches!(c.plugin(), Some("hosts" | "file")));
        only_forwards
            && forwards.peek().is_some()
            && forwards.all(|f| {
                f.forward_upstreams()
                    .is_ok_and(|u| !u.is_empty() && u.iter().all(|u| u.addr.ip().is_loopback()))
            })
    }

    fn parse_upstream(word: &str, tls_name: Option<&str>) -> Result<Upstream, String> {
        let (protocol, rest) = if let Some(r) = word.strip_prefix("tls://") {
            (Protocol::Tls, r)
        } else {
            (Protocol::Udp, word.strip_prefix("dns://").unwrap_or(word))
        };
        let default_port = if protocol == Protocol::Tls { 853 } else { 53 };
        let addr = rest
            .parse::<SocketAddr>()
            .ok()
            .or_else(|| {
                rest.trim_matches(['[', ']'])
                    .parse::<IpAddr>()
                    .ok()
                    .map(|ip| SocketAddr::new(ip, default_port))
            })
            .ok_or_else(|| {
                format!("upstream `{word}` is not an IP address with an optional port")
            })?;
        Ok(Upstream {
            addr,
            protocol,
            tls_name: (protocol == Protocol::Tls)
                .then(|| tls_name.map(String::from))
                .flatten(),
        })
    }
}
