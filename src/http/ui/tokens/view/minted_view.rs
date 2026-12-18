use askama::Template;

use crate::http::ui::Shell;

/// The one page that shows a new token's secret.
#[derive(Template)]
#[template(path = "token_minted.html")]
pub struct MintedView {
    pub title: &'static str,
    pub shell: Shell,
    pub name: String,
    pub token: String,
    pub rotated: bool,
}
