use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Params {
    pub dns: String,
}
