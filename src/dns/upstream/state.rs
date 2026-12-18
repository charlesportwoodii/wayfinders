use std::collections::HashMap;
use std::sync::Arc;

use hickory_proto::rr::Name;

use super::member::Member;
use crate::config::{SharedConfig, Upstream};
use crate::dns::PoolId;
use crate::errors::ForwardError;

#[derive(Default)]
pub(crate) struct State {
    forwards: HashMap<Name, Vec<Arc<Member>>>,
    default: Vec<Arc<Member>>,
    /// Every distinct upstream once; the health probe walks this list.
    pub(in crate::dns) all: Vec<Arc<Member>>,
}

impl State {
    pub(super) fn new(shared: &SharedConfig, old: &State) -> State {
        let mut all = Vec::new();
        let mut forwards = HashMap::new();
        for zone in &shared.forwards {
            let members = zone
                .upstreams
                .iter()
                .map(|u| Self::member_for(u, &mut all, old))
                .collect();
            forwards
                .entry(Self::pool_key(&zone.name))
                .or_insert(members);
        }
        let default = shared
            .default_upstreams
            .iter()
            .map(|u| Self::member_for(u, &mut all, old))
            .collect();
        State {
            forwards,
            default,
            all,
        }
    }

    /// The members of one pool, in listed order.
    pub(super) fn members(&self, pool: &PoolId) -> Result<&Vec<Arc<Member>>, ForwardError> {
        match pool {
            PoolId::Default => Ok(&self.default),
            PoolId::Forward(name) => self
                .forwards
                .get(&Self::pool_key(name))
                .ok_or_else(|| ForwardError::Failed(format!("no forward pool for {name}"))),
        }
    }

    /// Lowercase, absolute: `Lab` and `lab.` give the same key.
    fn pool_key(name: &Name) -> Name {
        let mut n = name.to_lowercase();
        n.set_fqdn(true);
        n
    }

    /// Every (pool, upstream address) pair, for the metric labels.
    pub(super) fn metric_keys(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .forwards
            .iter()
            .flat_map(|(name, members)| {
                let pool = PoolId::Forward(name.clone()).label();
                members
                    .iter()
                    .map(move |m| (pool.clone(), m.upstream.addr.to_string()))
            })
            .collect();
        out.extend(
            self.default
                .iter()
                .map(|m| (PoolId::Default.label(), m.upstream.addr.to_string())),
        );
        out
    }

    fn member_for(up: &Upstream, all: &mut Vec<Arc<Member>>, old: &State) -> Arc<Member> {
        if let Some(m) = all.iter().find(|m| m.upstream == *up) {
            return m.clone();
        }
        // Keep the health flag of an upstream that survives a reconfigure.
        let m = old
            .all
            .iter()
            .find(|m| m.upstream == *up)
            .cloned()
            .unwrap_or_else(|| Arc::new(Member::new(up.clone())));
        all.push(m.clone());
        m
    }
}
