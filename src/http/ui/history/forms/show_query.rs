use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ShowQuery {
    pub at: Option<u64>,
}
