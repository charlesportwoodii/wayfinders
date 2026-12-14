use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct LoginFields {
    pub username: String,
    pub password: String,
    pub csrf: String,
}
