use askama::Template;

use super::{ListenerRow, NodeCard, UpRow};
use crate::http::ui::Shell;

#[derive(Template)]
#[template(path = "status.html")]
pub struct StatusView {
    pub title: &'static str,
    pub shell: Shell,
    pub nodes: Vec<NodeCard>,
    pub peers_note: String,
    pub listeners: Vec<ListenerRow>,
    pub ups: Vec<UpRow>,
}
