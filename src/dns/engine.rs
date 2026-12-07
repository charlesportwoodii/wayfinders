use std::net::IpAddr;
use std::sync::Arc;

use async_trait::async_trait;
use hickory_proto::op::{Query, ResponseCode};
use hickory_proto::rr::rdata::{A, AAAA, PTR};
use hickory_proto::rr::{Name, RData, Record, RecordType};

use super::snapshot::{SharedSnapshot, Snapshot};
use crate::zone::Zone;

/// TTL of every override answer.
const OVERRIDE_TTL: u32 = 3600;
/// A CNAME chain longer than this is a loop.
const MAX_CNAME_HOPS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PoolId {
    /// The name is the forward zone name as written in the config.
    Forward(Name),
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forwarded {
    pub rcode: ResponseCode,
    pub answers: Vec<Record>,
    pub authority: Vec<Record>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ForwardError {
    #[error("upstream failed: {0}")]
    Failed(String),
}

#[async_trait]
pub trait Forwarder: Send + Sync {
    async fn forward(&self, pool: &PoolId, query: &Query) -> Result<Forwarded, ForwardError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Override,
    Zone,
    Forward(Name),
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub rcode: ResponseCode,
    pub answers: Vec<Record>,
    pub authority: Vec<Record>,
    pub authoritative: bool,
    /// Where the last part of the answer came from (after any CNAME chase).
    pub step: Step,
}

impl Resolution {
    fn servfail(step: Step) -> Self {
        Self {
            rcode: ResponseCode::ServFail,
            answers: Vec::new(),
            authority: Vec::new(),
            authoritative: false,
            step,
        }
    }
}

pub struct Engine {
    snapshot: SharedSnapshot,
    forwarder: Arc<dyn Forwarder>,
}

/// Result of one pass through overrides and zones.
enum Local {
    Answer(Vec<Record>),
    Nodata,
    Cname(Box<Record>, Name),
    Miss,
}

/// Case-insensitive, ignores the trailing dot.
fn same_name(a: &Name, b: &Name) -> bool {
    a.zone_of(b) && b.zone_of(a)
}

/// `anc` is a strict ancestor of `name`.
fn strict_ancestor(anc: &Name, name: &Name) -> bool {
    anc.zone_of(name) && !name.zone_of(anc)
}

fn depth(n: &Name) -> usize {
    n.iter().count()
}

/// Number of labels the two names share, counted from the root.
fn common_suffix(a: &Name, b: &Name) -> usize {
    a.iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x.eq_ignore_ascii_case(y))
        .count()
}

fn override_answer(snap: &Snapshot, name: &Name, qtype: RecordType) -> Local {
    let mut found = false;
    let mut answers = Vec::new();
    for e in &snap.overrides.entries {
        if !e.names.iter().any(|n| same_name(n, name)) {
            continue;
        }
        found = true;
        let data = match (e.ip, qtype) {
            (IpAddr::V4(ip), RecordType::A) => RData::A(A(ip)),
            (IpAddr::V6(ip), RecordType::AAAA) => RData::AAAA(AAAA(ip)),
            _ => continue,
        };
        answers.push(Record::from_rdata(name.clone(), OVERRIDE_TTL, data));
    }
    if found {
        return if answers.is_empty() {
            Local::Nodata
        } else {
            Local::Answer(answers)
        };
    }

    if qtype == RecordType::PTR {
        for e in &snap.overrides.entries {
            if e.ip.is_unspecified() || !same_name(&Name::from(e.ip), name) {
                continue;
            }
            answers.extend(e.names.iter().map(|n| {
                let mut target = n.clone();
                target.set_fqdn(true);
                Record::from_rdata(name.clone(), OVERRIDE_TTL, RData::PTR(PTR(target)))
            }));
        }
        if !answers.is_empty() {
            return Local::Answer(answers);
        }
    }
    Local::Miss
}

fn zone_for<'a>(snap: &'a Snapshot, name: &Name) -> Option<&'a Zone> {
    snap.zones
        .values()
        .filter(|z| z.origin.zone_of(name))
        .max_by_key(|z| depth(&z.origin))
}

fn record_of(r: &crate::zone::ZoneRecord, zone: &Zone, owner: &Name) -> Record {
    Record::from_rdata(owner.clone(), r.ttl.unwrap_or(zone.soa.ttl), r.data.clone())
}

fn zone_answer(zone: &Zone, name: &Name, qtype: RecordType) -> Local {
    // Below an NS delegation the zone does not speak for the name.
    let delegated = zone.records.iter().any(|r| {
        r.data.record_type() == RecordType::NS
            && !same_name(&r.name, &zone.origin)
            && strict_ancestor(&r.name, name)
    });
    if delegated {
        return Local::Miss;
    }

    // Owner whose records answer the query: the name itself, else a wildcard.
    let exact = |r: &&crate::zone::ZoneRecord| same_name(&r.name, name);
    let wildcard = wildcard_owner(zone, name);
    let pick = |r: &&crate::zone::ZoneRecord| match &wildcard {
        Some(w) => same_name(&r.name, w),
        None => exact(r),
    };
    if wildcard.is_none() && !zone.records.iter().any(|r| same_name(&r.name, name)) {
        return Local::Miss;
    }

    let typed: Vec<Record> = zone
        .records
        .iter()
        .filter(pick)
        .filter(|r| r.data.record_type() == qtype)
        .map(|r| record_of(r, zone, name))
        .collect();
    if !typed.is_empty() {
        return Local::Answer(typed);
    }
    if qtype != RecordType::CNAME {
        let cname = zone
            .records
            .iter()
            .filter(pick)
            .find_map(|r| match &r.data {
                RData::CNAME(c) => Some((r, c.0.clone())),
                _ => None,
            });
        if let Some((r, target)) = cname {
            return Local::Cname(Box::new(record_of(r, zone, name)), target);
        }
    }
    Local::Miss
}

/// The wildcard owner (`*.parent`) that covers `name`, if the name does not exist
/// and no existing name sits between it and the wildcard.
fn wildcard_owner(zone: &Zone, name: &Name) -> Option<Name> {
    let owners = || {
        zone.records
            .iter()
            .map(|r| &r.name)
            .chain(zone.raw.iter().map(|r| &r.name))
    };
    // The name exists (it owns records, or is an empty non-terminal).
    if owners().any(|o| name.zone_of(o)) {
        return None;
    }
    let best = zone
        .records
        .iter()
        .map(|r| &r.name)
        .filter(|o| o.is_wildcard() && o.base_name().zone_of(name))
        .max_by_key(|o| depth(o))?;
    let parent_depth = depth(best) - 1;
    // A closer existing name blocks the wildcard.
    if owners().any(|o| common_suffix(o, name) > parent_depth) {
        return None;
    }
    Some(best.clone())
}

impl Engine {
    pub fn new(snapshot: SharedSnapshot, forwarder: Arc<dyn Forwarder>) -> Engine {
        Engine {
            snapshot,
            forwarder,
        }
    }

    pub async fn resolve(&self, query: &Query) -> Resolution {
        let snap = self.snapshot.load_full();
        let mut chain: Vec<Record> = Vec::new();
        let mut q = query.clone();

        for _ in 0..=MAX_CNAME_HOPS {
            let qtype = q.query_type();
            let mut local = override_answer(&snap, q.name(), qtype);
            let mut step = Step::Override;
            if matches!(local, Local::Miss) {
                step = Step::Zone;
                local = match zone_for(&snap, q.name()) {
                    Some(z) => zone_answer(z, q.name(), qtype),
                    None => Local::Miss,
                };
            }

            match local {
                Local::Answer(mut a) => {
                    chain.append(&mut a);
                    return done(chain, step);
                }
                Local::Nodata => return done(chain, step),
                Local::Cname(rec, target) => {
                    chain.push(*rec);
                    q = Query::query(target, qtype);
                    q.set_query_class(query.query_class());
                }
                Local::Miss => {
                    let (pool, step) = pick_pool(&snap, q.name());
                    return match self.forwarder.forward(&pool, &q).await {
                        Ok(f) => {
                            chain.extend(f.answers);
                            Resolution {
                                rcode: f.rcode,
                                answers: chain,
                                authority: f.authority,
                                authoritative: false,
                                step,
                            }
                        }
                        Err(_) => Resolution::servfail(step),
                    };
                }
            }
        }
        Resolution::servfail(Step::Zone)
    }
}

fn done(answers: Vec<Record>, step: Step) -> Resolution {
    Resolution {
        rcode: ResponseCode::NoError,
        answers,
        authority: Vec::new(),
        authoritative: true,
        step,
    }
}

fn pick_pool(snap: &Snapshot, name: &Name) -> (PoolId, Step) {
    match snap
        .shared
        .forwards
        .iter()
        .filter(|f| f.name.zone_of(name))
        .max_by_key(|f| depth(&f.name))
    {
        Some(f) => (
            PoolId::Forward(f.name.clone()),
            Step::Forward(f.name.clone()),
        ),
        None => (PoolId::Default, Step::Default),
    }
}
