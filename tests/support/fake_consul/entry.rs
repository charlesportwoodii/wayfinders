#[derive(Clone)]
pub struct Entry {
    pub value: Vec<u8>,
    pub flags: u64,
    pub modify_index: u64,
    pub session: Option<String>,
}
