use askama::Template;

use crate::http::ui::Shell;

#[derive(Template)]
#[template(path = "home.html")]
pub(super) struct HomeView {
    pub title: &'static str,
    pub shell: Shell,
}
