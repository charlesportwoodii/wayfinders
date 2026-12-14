use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ShowQuery {
    pub edit: Option<usize>,
}
