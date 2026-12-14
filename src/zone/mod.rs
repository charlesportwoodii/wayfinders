//! Zone model: parse zone text into a `Zone`, write it back, bump the SOA serial.

use chrono::NaiveDate;
use hickory_proto::rr::Name;

use crate::errors::ZoneError;
use parser::ZoneParser;
use writer::ZoneWriter;

mod line;
mod parser;
mod raw_record;
mod soa_fields;
mod soa_serial;
mod writer;
mod zone_record;

pub use raw_record::RawRecord;
pub use soa_fields::SoaFields;
pub use soa_serial::SoaSerial;
pub use zone_record::ZoneRecord;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    pub origin: Name,
    pub soa: SoaFields,
    pub records: Vec<ZoneRecord>,
    pub raw: Vec<RawRecord>,
}

impl Zone {
    pub fn parse(origin: &str, text: &str) -> Result<Zone, ZoneError> {
        ZoneParser::parse(origin, text)
    }

    pub fn to_text(&self) -> String {
        ZoneWriter::to_text(self)
    }

    pub fn bump_serial(&mut self, today: NaiveDate) {
        self.soa.serial = SoaSerial::next(self.soa.serial, today);
    }

    /// Records plus raw records. The SOA is not counted.
    pub fn record_count(&self) -> usize {
        self.records.len() + self.raw.len()
    }
}
