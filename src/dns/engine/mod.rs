mod forwarded;
mod forwarder;
mod local;
mod name_math;
mod pool_id;
mod resolution;
mod step;

use std::net::IpAddr;
use std::sync::Arc;

use hickory_proto::op::{Query, ResponseCode};
use hickory_proto::rr::rdata::{A, AAAA, PTR};
use hickory_proto::rr::{Name, RData, Record, RecordType};

pub use forwarded::Forwarded;
pub use forwarder::Forwarder;
pub use pool_id::PoolId;
pub use resolution::Resolution;
pub use step::Step;

use local::Local;
use name_math::NameMath;

use super::snapshot::{SharedSnapshot, Snapshot};
use crate::zone::Zone;

/// A CNAME chain longer than this is a loop.
const MAX_CNAME_HOPS: usize = 8;

pub struct Engine {
    snapshot: SharedSnapshot,
    forwarder: Arc<dyn Forwarder>,
}

impl Engine {
    /// TTL of every override answer.
    pub const OVERRIDE_TTL: u32 = 3600;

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
            let mut local = Self::override_answer(&snap, q.name(), qtype);
            let mut step = Step::Override;
            let mut zone = None;
            if matches!(local, Local::Miss) {
                step = Step::Zone;
                local = match Self::zone_for(&snap, q.name()) {
                    Some(z) => {
                        zone = Some(&z.origin);
                        Self::zone_answer(z, q.name(), qtype)
                    }
                    None => Local::Miss,
                };
            }

            match local {
                Local::Answer(mut a) => {
                    chain.append(&mut a);
                    return Self::done(chain, step, zone.cloned());
                }
                Local::Nodata => return Self::done(chain, step, zone.cloned()),
                Local::Cname(rec, target) => {
                    chain.push(*rec);
                    q = Query::query(target, qtype);
                    q.set_query_class(query.query_class());
                }
                Local::Miss => {
                    let (pool, step) = Self::pick_pool(&snap, q.name());
                    return match self.forwarder.forward(&pool, &q).await {
                        Ok(f) => {
                            chain.extend(f.answers);
                            Resolution {
                                rcode: f.rcode,
                                answers: chain,
                                authority: f.authority,
                                authoritative: false,
                                step,
                                zone: None,
                            }
                        }
                        Err(_) => Resolution::servfail(step),
                    };
                }
            }
        }
        Resolution::servfail(Step::Zone)
    }

    fn override_answer(snap: &Snapshot, name: &Name, qtype: RecordType) -> Local {
        let mut found = false;
        let mut answers = Vec::new();
        for e in &snap.overrides.entries {
            if !e.names.iter().any(|n| NameMath::same_name(n, name)) {
                continue;
            }
            found = true;
            let data = match (e.ip, qtype) {
                (IpAddr::V4(ip), RecordType::A) => RData::A(A(ip)),
                (IpAddr::V6(ip), RecordType::AAAA) => RData::AAAA(AAAA(ip)),
                _ => continue,
            };
            answers.push(Record::from_rdata(name.clone(), Self::OVERRIDE_TTL, data));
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
                if e.ip.is_unspecified() || !NameMath::same_name(&Name::from(e.ip), name) {
                    continue;
                }
                answers.extend(e.names.iter().map(|n| {
                    let mut target = n.clone();
                    target.set_fqdn(true);
                    Record::from_rdata(name.clone(), Self::OVERRIDE_TTL, RData::PTR(PTR(target)))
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
            .max_by_key(|z| NameMath::depth(&z.origin))
    }

    fn record_of(r: &crate::zone::ZoneRecord, zone: &Zone, owner: &Name) -> Record {
        Record::from_rdata(owner.clone(), r.ttl.unwrap_or(zone.soa.ttl), r.data.clone())
    }

    fn zone_answer(zone: &Zone, name: &Name, qtype: RecordType) -> Local {
        // Below an NS delegation the zone does not speak for the name.
        let delegated = zone.records.iter().any(|r| {
            r.data.record_type() == RecordType::NS
                && !NameMath::same_name(&r.name, &zone.origin)
                && NameMath::strict_ancestor(&r.name, name)
        });
        if delegated {
            return Local::Miss;
        }

        // Owner whose records answer the query: the name itself, else a wildcard.
        let exact = |r: &&crate::zone::ZoneRecord| NameMath::same_name(&r.name, name);
        let wildcard = Self::wildcard_owner(zone, name);
        let pick = |r: &&crate::zone::ZoneRecord| match &wildcard {
            Some(w) => NameMath::same_name(&r.name, w),
            None => exact(r),
        };
        if wildcard.is_none()
            && !zone
                .records
                .iter()
                .any(|r| NameMath::same_name(&r.name, name))
        {
            return Local::Miss;
        }

        let typed: Vec<Record> = zone
            .records
            .iter()
            .filter(pick)
            .filter(|r| r.data.record_type() == qtype)
            .map(|r| Self::record_of(r, zone, name))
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
                return Local::Cname(Box::new(Self::record_of(r, zone, name)), target);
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
            .max_by_key(|o| NameMath::depth(o))?;
        let parent_depth = NameMath::depth(best) - 1;
        // A closer existing name blocks the wildcard.
        if owners().any(|o| NameMath::common_suffix(o, name) > parent_depth) {
            return None;
        }
        Some(best.clone())
    }

    fn done(answers: Vec<Record>, step: Step, zone: Option<Name>) -> Resolution {
        Resolution {
            rcode: ResponseCode::NoError,
            answers,
            authority: Vec::new(),
            authoritative: true,
            step,
            zone,
        }
    }

    fn pick_pool(snap: &Snapshot, name: &Name) -> (PoolId, Step) {
        match snap
            .shared
            .forwards
            .iter()
            .filter(|f| f.name.zone_of(name))
            .max_by_key(|f| NameMath::depth(&f.name))
        {
            Some(f) => (
                PoolId::Forward(f.name.clone()),
                Step::Forward(f.name.clone()),
            ),
            None => (PoolId::Default, Step::Default),
        }
    }
}
