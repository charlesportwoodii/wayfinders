use std::net::SocketAddr;

use crate::config::SharedConfig;

pub struct UpRow {
    pub dot: &'static str,
    pub addr: String,
    pub group: String,
}

impl UpRow {
    pub fn of(shared: &SharedConfig, addr: SocketAddr, ok: bool) -> UpRow {
        UpRow {
            dot: if ok { "dot" } else { "dot bad" },
            group: Self::group_of(shared, addr),
            addr: addr.to_string(),
        }
    }

    /// `default`, or the forward zone the upstream belongs to.
    fn group_of(shared: &SharedConfig, addr: SocketAddr) -> String {
        shared
            .forwards
            .iter()
            .find(|z| z.upstreams.iter().any(|u| u.addr == addr))
            .map(|z| z.name.to_ascii().trim_end_matches('.').to_string())
            .unwrap_or_else(|| "default".into())
    }
}
