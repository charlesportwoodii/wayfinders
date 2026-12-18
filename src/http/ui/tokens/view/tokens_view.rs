use askama::Template;

use super::Row;
use crate::http::ui::tokens::forms::TokenForm;
use crate::http::ui::{Banner, Shell};

#[derive(Template)]
#[template(path = "tokens.html")]
pub struct TokensView {
    pub title: &'static str,
    pub shell: Shell,
    pub rows: Vec<Row>,
    pub banner: Option<Banner>,
    pub form: TokenForm,
}
