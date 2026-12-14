use askama::Template;

use super::{FormView, Row};
use crate::http::ui::{Banner, Shell};

#[derive(Template)]
#[template(path = "overrides.html")]
pub struct OverridesView {
    pub title: &'static str,
    pub shell: Shell,
    pub index: u64,
    pub rows: Vec<Row>,
    pub banner: Option<Banner>,
    pub form: FormView,
}
