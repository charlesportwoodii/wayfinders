use hickory_proto::rr::Name;
use serde::Deserialize;

use crate::http::ui::NameInput;
use crate::http::ui::zones::view::Row;
use crate::http::ui::zones::{RecordKind, Ttl};
use crate::zone::ZoneRecord;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct RecordForm {
    pub index: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    pub value: String,
    pub ttl: String,
    pub note: String,
}

impl RecordForm {
    /// The form as it looks when an existing record is opened for editing.
    pub fn of_record(r: &ZoneRecord, origin: &Name) -> RecordForm {
        RecordForm {
            kind: RecordKind::kind_of(&r.data),
            name: Row::relative(&r.name, origin),
            value: RecordKind::value_of(&r.data),
            ttl: r.ttl.map(|t| t.to_string()).unwrap_or_default(),
            note: r.note.clone().unwrap_or_default(),
            ..RecordForm::default()
        }
    }

    pub fn build_record(&self, origin: &Name) -> Result<ZoneRecord, String> {
        let name = NameInput::normalize(&self.name, origin).map_err(|e| e.to_string())?;
        let ttl = Ttl::parse(&self.ttl)?;
        let data = RecordKind::parse_value(self.kind.trim(), &self.value, origin)?;
        let note = Some(self.note.trim())
            .filter(|n| !n.is_empty())
            .map(str::to_string);
        Ok(ZoneRecord {
            name,
            ttl,
            data,
            note,
        })
    }
}
