use askama::Template;

use super::{DiffLine, Item, Version};
use crate::http::ui::history::ItemKey;
use crate::http::ui::{Banner, Shell};

#[derive(Template)]
#[template(path = "history.html")]
pub struct HistoryView {
    pub title: &'static str,
    pub shell: Shell,
    pub key: String,
    pub enc: String,
    pub items: Vec<Item>,
    pub versions: Vec<Version>,
    pub diff: Vec<DiffLine>,
    pub heading: String,
    pub effect: String,
    pub at: String,
    pub live_index: u64,
    pub banner: Option<Banner>,
}

impl HistoryView {
    /// A page with no versions and no diff.
    pub fn empty(shell: Shell, key: &str, items: Vec<Item>, banner: Option<Banner>) -> HistoryView {
        HistoryView {
            title: "history",
            shell,
            key: key.to_string(),
            enc: ItemKey::encode(key),
            items,
            versions: Vec::new(),
            diff: Vec::new(),
            heading: String::new(),
            effect: String::new(),
            at: String::new(),
            live_index: 0,
            banner,
        }
    }
}
