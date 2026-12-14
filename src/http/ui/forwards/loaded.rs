use crate::config::SharedConfig;

pub struct Loaded {
    pub shared: SharedConfig,
    pub index: u64,
    pub unreadable: Option<String>,
}
