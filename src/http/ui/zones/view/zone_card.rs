use std::collections::BTreeMap;

use hickory_proto::rr::Name;

use crate::http::ui::zones::RecordKind;
use crate::zone::Zone;

pub struct ZoneCard {
    pub name: String,
    pub count: usize,
    pub serial: u32,
    pub mix: String,
}

impl ZoneCard {
    pub fn of(name: &Name, z: &Zone) -> ZoneCard {
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        for r in &z.records {
            *kinds.entry(RecordKind::kind_of(&r.data)).or_default() += 1;
        }
        for r in &z.raw {
            *kinds.entry(RecordKind::raw_kind(&r.text)).or_default() += 1;
        }
        ZoneCard {
            name: name.to_ascii().trim_end_matches('.').to_string(),
            count: z.record_count(),
            serial: z.soa.serial,
            mix: kinds
                .iter()
                .map(|(k, n)| format!("{n} {k}"))
                .collect::<Vec<_>>()
                .join(", "),
        }
    }
}
