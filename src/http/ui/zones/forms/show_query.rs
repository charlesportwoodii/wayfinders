use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ShowQuery {
    pub q: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub edit: Option<usize>,
}
