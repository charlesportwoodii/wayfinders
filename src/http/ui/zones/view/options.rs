use super::FormView;
use crate::http::ui::Banner;

/// What a zone page shows besides the zone: a banner, a form and the filters.
#[derive(Default)]
pub struct ViewOptions {
    pub banner: Option<Banner>,
    pub form: Option<FormView>,
    pub q: String,
    pub kind: String,
}
