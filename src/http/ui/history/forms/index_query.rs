use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct IndexQuery {
    pub item: String,
}
