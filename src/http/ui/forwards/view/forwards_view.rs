use askama::Template;

use super::{FormView, Group};
use crate::http::ui::{Banner, Shell};

#[derive(Template)]
#[template(path = "forwards.html")]
pub struct ForwardsView {
    pub title: &'static str,
    pub shell: Shell,
    pub index: u64,
    pub groups: Vec<Group>,
    pub max_ttl: u32,
    pub size: usize,
    pub banner: Option<Banner>,
    pub form: FormView,
}
