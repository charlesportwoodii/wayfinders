use hickory_proto::rr::{Name, Record};

/// Result of one pass through overrides and zones.
pub(super) enum Local {
    Answer(Vec<Record>),
    Nodata,
    Cname(Box<Record>, Name),
    Miss,
}
