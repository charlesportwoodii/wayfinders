//! The API's DNS record object and its mapping to zone records and overrides.

mod dns_record;
mod override_lines;
mod record_filter;
mod record_id;
mod record_input;
mod record_mapper;
mod records_query;
mod srv_data;

pub use dns_record::DnsRecord;
pub use override_lines::OverrideLines;
pub use record_filter::RecordFilter;
pub use record_id::RecordId;
pub use record_input::RecordInput;
pub use record_mapper::RecordMapper;
pub use records_query::RecordsQuery;
pub use srv_data::SrvData;
