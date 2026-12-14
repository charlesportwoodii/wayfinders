use askama::Template;

use crate::http::ui::Shell;

#[derive(Template)]
#[template(path = "login.html")]
pub(super) struct LoginView {
    pub title: &'static str,
    pub shell: Shell,
    pub csrf: String,
    pub error: bool,
}
