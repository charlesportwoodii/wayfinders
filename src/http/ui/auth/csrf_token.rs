use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct CsrfToken {
    pub csrf: String,
}
