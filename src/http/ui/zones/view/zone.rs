use askama::Template;

use super::{Chip, FormView, Row, SoaView};
use crate::http::ui::{Banner, Shell};

#[derive(Template)]
#[template(path = "zone.html")]
pub struct ZoneView {
    pub title: String,
    pub shell: Shell,
    pub zone: String,
    pub index: u64,
    pub total: usize,
    pub rows: Vec<Row>,
    pub q: String,
    pub kind: String,
    pub filtered: bool,
    pub chips: Vec<Chip>,
    pub banner: Option<Banner>,
    pub form: FormView,
    pub soa: SoaView,
}
