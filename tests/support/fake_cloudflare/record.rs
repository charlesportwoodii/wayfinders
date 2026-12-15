use std::time::Instant;

#[derive(Clone)]
pub struct Record {
    pub zone_id: String,
    pub id: String,
    pub name: String,
    pub content: String,
    pub created: Instant,
}
