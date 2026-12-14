use hickory_proto::rr::{Name, RecordType};

use super::parser::ZoneParser;

/// A record of any other type, kept as the text line it came in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRecord {
    pub name: Name,
    pub text: String,
}

impl RawRecord {
    /// Type of a raw record text line. The text always starts with the owner name.
    pub(crate) fn type_of(text: &str) -> RecordType {
        ZoneParser::type_of(text)
    }
}
