use std::collections::BTreeMap;

use super::entry::Entry;

#[derive(Default)]
pub struct Inner {
    pub data: BTreeMap<String, Entry>,
    pub index: u64,
    pub tokens: Vec<Option<String>>,
    pub required_token: Option<String>,
}
