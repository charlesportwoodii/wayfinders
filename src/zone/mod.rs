//! Zone model: parse zone text into a `Zone`, write it back, bump the SOA serial.

pub mod parse;
pub mod serial;
pub mod write;

use chrono::NaiveDate;
use hickory_proto::rr::{Name, RData};

pub use parse::parse;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ZoneError {
    #[error("zone text is invalid: {0}")]
    Parse(String),
    #[error("not supported: {0}")]
    Unsupported(String),
    #[error("zone has no SOA record")]
    MissingSoa,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoaFields {
    pub mname: Name,
    pub rname: Name,
    pub serial: u32,
    pub refresh: u32,
    pub retry: u32,
    pub expire: u32,
    pub minimum: u32,
    /// TTL of the SOA record. Also the default TTL (`$TTL`) of the zone.
    pub ttl: u32,
}

/// A record of a type the UI can edit (A, AAAA, CNAME, TXT, MX, SRV, NS).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneRecord {
    /// Absolute and lowercase.
    pub name: Name,
    /// `None` means the zone default TTL (`SoaFields::ttl`).
    pub ttl: Option<u32>,
    pub data: RData,
    pub note: Option<String>,
}

/// A record of any other type, kept as the text line it came in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRecord {
    pub name: Name,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    pub origin: Name,
    pub soa: SoaFields,
    pub records: Vec<ZoneRecord>,
    pub raw: Vec<RawRecord>,
}

impl Zone {
    pub fn to_text(&self) -> String {
        write::to_text(self)
    }

    pub fn bump_serial(&mut self, today: NaiveDate) {
        self.soa.serial = serial::next(self.soa.serial, today);
    }

    /// Records plus raw records. The SOA is not counted.
    pub fn record_count(&self) -> usize {
        self.records.len() + self.raw.len()
    }
}
