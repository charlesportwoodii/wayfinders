use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use hickory_proto::rr::Name;

use super::labels::RcodeLabel;

/// Per-zone query counters, one row of response codes per zone. Rebuilt when the zones change.
pub struct ZoneTable {
    names: Vec<Name>,
    index: HashMap<Name, usize>,
    counts: Vec<AtomicU64>,
}

impl ZoneTable {
    /// A table for `names`, carrying over the counts of zones `old` already had.
    pub fn new(names: &[Name], old: Option<&ZoneTable>) -> ZoneTable {
        let mut names: Vec<Name> = names.iter().map(Self::key).collect();
        names.sort();
        names.dedup();
        let index = names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), i))
            .collect();
        let counts = (0..names.len() * RcodeLabel::COUNT)
            .map(|_| AtomicU64::new(0))
            .collect();
        let table = ZoneTable {
            names,
            index,
            counts,
        };
        if let Some(old) = old {
            for (i, n) in table.names.iter().enumerate() {
                if let Some(&j) = old.index.get(n) {
                    for r in 0..RcodeLabel::COUNT {
                        let v = old.counts[j * RcodeLabel::COUNT + r].load(Ordering::Relaxed);
                        table.counts[i * RcodeLabel::COUNT + r].store(v, Ordering::Relaxed);
                    }
                }
            }
        }
        table
    }

    /// Counts one answer from `zone`. A zone not in the table is not counted.
    pub fn add(&self, zone: &Name, rcode: RcodeLabel) {
        if let Some(&i) = self.index.get(zone) {
            self.counts[i * RcodeLabel::COUNT + rcode.index()].fetch_add(1, Ordering::Relaxed);
        }
    }

    /// `(zone, rcode, count)` for every cell.
    pub fn read(&self) -> Vec<(String, RcodeLabel, u64)> {
        let mut out = Vec::with_capacity(self.counts.len());
        for (i, n) in self.names.iter().enumerate() {
            let zone = n.to_ascii().trim_end_matches('.').to_string();
            for r in RcodeLabel::ALL {
                let v = self.counts[i * RcodeLabel::COUNT + r.index()].load(Ordering::Relaxed);
                out.push((zone.clone(), r, v));
            }
        }
        out
    }

    /// Lowercase and absolute, the form the engine matches zones in.
    fn key(n: &Name) -> Name {
        let mut k = n.to_lowercase();
        k.set_fqdn(true);
        k
    }
}
