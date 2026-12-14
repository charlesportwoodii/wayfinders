use askama::Template;

use super::{AddZone, ZoneCard};
use crate::http::ui::{Banner, Shell};

#[derive(Template)]
#[template(path = "zones.html")]
pub struct ZoneListView {
    pub title: &'static str,
    pub shell: Shell,
    pub zones: Vec<ZoneCard>,
    pub banner: Option<Banner>,
    pub add: AddZone,
}
