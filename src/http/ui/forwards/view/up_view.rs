use crate::config::{Protocol, Upstream};

pub struct UpView {
    pub order: usize,
    pub addr: String,
    pub proto: &'static str,
    pub proto_cls: &'static str,
    pub tls: String,
    pub dot: &'static str,
    pub state: &'static str,
}

impl UpView {
    /// The rows of one group, each marked with what the health probe last saw.
    pub fn list(list: &[Upstream], health: &[(Upstream, bool)]) -> Vec<UpView> {
        list.iter()
            .enumerate()
            .map(|(i, u)| {
                let (dot, state) = match health.iter().find(|(h, _)| h == u) {
                    Some((_, true)) => ("dot", "Healthy"),
                    Some((_, false)) => ("dot bad", "Not answering"),
                    None => ("dot warn", "Not checked yet"),
                };
                let tls = u.protocol == Protocol::Tls;
                UpView {
                    order: i + 1,
                    addr: u.addr.to_string(),
                    proto: if tls {
                        "DoT"
                    } else if u.protocol == Protocol::Tcp {
                        "TCP"
                    } else {
                        "UDP"
                    },
                    proto_cls: if tls { "badge t-A" } else { "badge" },
                    tls: if tls {
                        u.tls_name.clone().unwrap_or_default()
                    } else {
                        "No TLS".into()
                    },
                    dot,
                    state,
                }
            })
            .collect()
    }
}
