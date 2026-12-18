use super::{AppState, Authed, ShellProblem};

/// The values `base.html` needs on every page.
pub struct Shell {
    pub version: &'static str,
    pub node_name: String,
    pub csrf: String,
    /// Nav entry to mark: `zones`, `overrides`, `forwarding`, `history`, `status` or `tokens`.
    pub active: &'static str,
    pub dot: &'static str,
    pub state: &'static str,
    /// What the syncer holds back. Every page lists these above its content.
    pub problems: Vec<ShellProblem>,
}

impl Shell {
    /// The shell of a logged-in page.
    pub fn new(st: &AppState, authed: &Authed, active: &'static str) -> Shell {
        let status = st.sync.status();
        let up = status.consul_ok;
        Shell {
            problems: status
                .problems
                .into_iter()
                .map(|p| ShellProblem {
                    key: p.key,
                    detail: p.detail,
                })
                .collect(),
            csrf: authed.csrf.clone(),
            active,
            dot: if up { "dot" } else { "dot warn" },
            state: if up {
                "Consul reachable"
            } else {
                "Consul unreachable"
            },
            ..Shell::anon(st)
        }
    }

    /// For pages before login: no token, no nav state.
    pub fn anon(st: &AppState) -> Shell {
        Shell {
            version: env!("CARGO_PKG_VERSION"),
            node_name: st.node_name.clone(),
            csrf: String::new(),
            active: "",
            dot: "dot",
            state: "",
            problems: Vec::new(),
        }
    }
}
