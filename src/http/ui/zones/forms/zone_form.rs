use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ZoneForm {
    pub name: String,
    pub mname: String,
    pub rname: String,
}
