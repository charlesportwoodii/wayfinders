use std::net::SocketAddr;

use hickory_proto::rr::Name;
use serde::Deserialize;

use crate::config::{ForwardZone, Protocol, SharedConfig, Upstream};
use crate::http::ui::forwards::ZoneLabel;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct SaveForm {
    pub action: String,
    pub index: u64,
    pub group: String,
    pub row: usize,
    pub name: String,
    pub address: String,
    pub protocol: String,
    pub tls_name: String,
    pub max_ttl: String,
    pub size: String,
}

impl SaveForm {
    fn upstream(&self) -> Result<Upstream, String> {
        let addr = self.address.trim();
        let addr = addr
            .parse::<SocketAddr>()
            .map_err(|_| format!("`{addr}` is not an address with a port, like 192.0.2.53:853"))?;
        let protocol = match self.protocol.trim() {
            "" | "udp" => Protocol::Udp,
            "tcp" => Protocol::Tcp,
            "tls" => Protocol::Tls,
            other => return Err(format!("`{other}` is not udp, tcp or tls")),
        };
        let tls_name = Some(self.tls_name.trim())
            .filter(|n| !n.is_empty() && protocol == Protocol::Tls)
            .map(str::to_string);
        Ok(Upstream {
            addr,
            protocol,
            tls_name,
        })
    }

    fn group_mut<'a>(s: &'a mut SharedConfig, id: &str) -> Option<&'a mut Vec<Upstream>> {
        if id == ZoneLabel::DEFAULT {
            return Some(&mut s.default_upstreams);
        }
        s.forwards
            .iter_mut()
            .find(|z| ZoneLabel::of(z) == id)
            .map(|z| &mut z.upstreams)
    }

    /// Apply the posted change to `s`. The error is a message for the person.
    pub fn apply(&self, s: &mut SharedConfig) -> Result<(), String> {
        match self.action.as_str() {
            "add_zone" => {
                let label = self.name.trim().trim_end_matches('.').to_ascii_lowercase();
                if label.is_empty() || label == ZoneLabel::DEFAULT {
                    return Err(format!(
                        "`{}` is not a zone name to forward",
                        self.name.trim()
                    ));
                }
                let name = Name::from_ascii(&label)
                    .map_err(|_| format!("`{label}` is not a valid zone name"))?;
                if s.forwards.iter().any(|z| ZoneLabel::of(z) == label) {
                    return Err(format!("{label} is already forwarded"));
                }
                s.forwards.push(ForwardZone {
                    name,
                    upstreams: vec![self.upstream()?],
                });
            }
            "add_upstream" => {
                let u = self.upstream()?;
                Self::group_mut(s, &self.group)
                    .ok_or_else(|| "That group no longer exists.".to_string())?
                    .push(u);
            }
            "remove_upstream" => {
                let list = Self::group_mut(s, &self.group)
                    .ok_or_else(|| "That group no longer exists.".to_string())?;
                if self.row >= list.len() {
                    return Err("That upstream no longer exists.".into());
                }
                list.remove(self.row);
            }
            "remove_zone" => {
                let before = s.forwards.len();
                s.forwards.retain(|z| ZoneLabel::of(z) != self.group);
                if s.forwards.len() == before {
                    return Err("That forward zone no longer exists.".into());
                }
            }
            "cache" => {
                s.cache.max_ttl = self
                    .max_ttl
                    .trim()
                    .parse()
                    .map_err(|_| "Longest TTL must be a whole number of seconds".to_string())?;
                s.cache.size = self
                    .size
                    .trim()
                    .parse()
                    .map_err(|_| "Entries must be a whole number".to_string())?;
            }
            other => return Err(format!("`{other}` is not something this page does")),
        }
        Ok(())
    }
}
