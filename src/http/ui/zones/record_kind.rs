use std::net::{Ipv4Addr, Ipv6Addr};

use hickory_proto::rr::rdata::{A, AAAA, CNAME, MX, NS, SRV, TXT};
use hickory_proto::rr::{Name, RData};

use crate::errors::NameError;
use crate::http::ui::NameInput;
use crate::zone::RawRecord;

pub struct RecordKind;

impl RecordKind {
    pub const TYPES: [&'static str; 7] = ["A", "AAAA", "CNAME", "TXT", "MX", "SRV", "NS"];

    pub fn kind_of(data: &RData) -> String {
        data.record_type().to_string()
    }

    pub fn value_of(data: &RData) -> String {
        match data {
            RData::TXT(t) => t
                .txt_data
                .iter()
                .map(|c| String::from_utf8_lossy(c).into_owned())
                .collect(),
            d => d.to_string(),
        }
    }

    pub fn raw_kind(text: &str) -> String {
        let t = RawRecord::type_of(text).to_string();
        if t.starts_with("Unknown") {
            "RAW".into()
        } else {
            t
        }
    }

    pub fn parse_value(kind: &str, v: &str, origin: &Name) -> Result<RData, String> {
        let v = v.trim();
        let target =
            |s: &str| NameInput::record_target(s, origin).map_err(|e: NameError| e.to_string());
        match kind {
            "A" => v
                .parse::<Ipv4Addr>()
                .map(|a| RData::A(A(a)))
                .map_err(|_| format!("`{v}` is not an IPv4 address")),
            "AAAA" => v
                .parse::<Ipv6Addr>()
                .map(|a| RData::AAAA(AAAA(a)))
                .map_err(|_| format!("`{v}` is not an IPv6 address")),
            "CNAME" => Ok(RData::CNAME(CNAME(target(v)?))),
            "NS" => Ok(RData::NS(NS(target(v)?))),
            "TXT" => {
                if v.is_empty() {
                    return Err("The text is empty".into());
                }
                TXT::try_new(v.as_bytes().chunks(255))
                    .map(RData::TXT)
                    .map_err(|_| "The text is too long for one TXT record".to_string())
            }
            "MX" => {
                let p: Vec<&str> = v.split_whitespace().collect();
                let [pref, host] = p[..] else {
                    return Err("MX needs a priority and a name, like `10 mail`".into());
                };
                let pref = pref
                    .parse::<u16>()
                    .map_err(|_| format!("`{pref}` is not a priority from 0 to 65535"))?;
                Ok(RData::MX(MX::new(pref, target(host)?)))
            }
            "SRV" => {
                let p: Vec<&str> = v.split_whitespace().collect();
                let [prio, weight, port, host] = p[..] else {
                    return Err(
                        "SRV needs priority, weight, port and a name, like `10 5 5060 sip`".into(),
                    );
                };
                let num = |label: &str, s: &str| {
                    s.parse::<u16>()
                        .map_err(|_| format!("{label} `{s}` must be a number from 0 to 65535"))
                };
                Ok(RData::SRV(SRV::new(
                    num("Priority", prio)?,
                    num("Weight", weight)?,
                    num("Port", port)?,
                    target(host)?,
                )))
            }
            other => Err(format!("`{other}` is not a record type you can add here")),
        }
    }
}
