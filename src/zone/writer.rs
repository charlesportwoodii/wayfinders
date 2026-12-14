use std::fmt::Write;

use hickory_proto::rr::{Name, RData};

use super::{RawRecord, Zone};

pub(super) struct ZoneWriter;

impl ZoneWriter {
    pub(super) const HEADER: &str = "; managed by wayfinder, edit in the UI";

    pub(super) fn to_text(zone: &Zone) -> String {
        let soa = &zone.soa;
        let mut out = String::new();
        let _ = writeln!(out, "{}", Self::HEADER);
        let _ = writeln!(out, "$ORIGIN {}", zone.origin);
        let _ = writeln!(out, "$TTL {}", soa.ttl);
        let _ = writeln!(out, "{} IN SOA {} {} (", zone.origin, soa.mname, soa.rname);
        let _ = writeln!(out, "    {} ; serial", soa.serial);
        let _ = writeln!(out, "    {} ; refresh", soa.refresh);
        let _ = writeln!(out, "    {} ; retry", soa.retry);
        let _ = writeln!(out, "    {} ; expire", soa.expire);
        let _ = writeln!(out, "    {} ) ; minimum", soa.minimum);

        let mut lines: Vec<(&Name, u16, String)> = Vec::with_capacity(zone.record_count());
        for r in &zone.records {
            let mut line = format!("{} ", r.name);
            if let Some(ttl) = r.ttl {
                let _ = write!(line, "{ttl} ");
            }
            let _ = write!(
                line,
                "IN {} {}",
                r.data.record_type(),
                Self::rdata_text(&r.data)
            );
            if let Some(note) = &r.note {
                let _ = write!(line, " ; {}", note.replace(['\r', '\n'], " "));
            }
            lines.push((&r.name, u16::from(r.data.record_type()), line));
        }
        for r in &zone.raw {
            lines.push((
                &r.name,
                u16::from(RawRecord::type_of(&r.text)),
                r.text.clone(),
            ));
        }
        lines.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));

        out.push('\n');
        for (_, _, line) in lines {
            let _ = writeln!(out, "{line}");
        }
        out
    }

    /// Presentation text of the rdata. TXT strings are quoted and escaped so they
    /// parse back to the same bytes.
    fn rdata_text(data: &RData) -> String {
        let RData::TXT(txt) = data else {
            return data.to_string();
        };
        let mut parts = Vec::new();
        for chunk in txt.txt_data.iter() {
            let mut q = String::from("\"");
            for &b in chunk.iter() {
                match b {
                    b'"' | b'\\' => {
                        q.push('\\');
                        q.push(char::from(b));
                    }
                    0x20..=0x7e => q.push(char::from(b)),
                    _ => {
                        let _ = write!(q, "\\{b:03}");
                    }
                }
            }
            q.push('"');
            parts.push(q);
        }
        parts.join(" ")
    }
}
