use crate::http::ui::zones::RecordKind;
use crate::http::ui::zones::forms::RecordForm;

#[derive(Clone)]
pub struct FormView {
    pub title: &'static str,
    pub action: String,
    pub submit: &'static str,
    pub editing: bool,
    pub name: String,
    pub value: String,
    pub ttl: String,
    pub note: String,
    pub types: Vec<(&'static str, bool)>,
}

impl FormView {
    pub fn new(zone: &str, kind: &str) -> FormView {
        FormView {
            title: "New record",
            action: format!("/zones/{zone}/records"),
            submit: "Save record",
            editing: false,
            name: String::new(),
            value: String::new(),
            ttl: String::new(),
            note: String::new(),
            types: RecordKind::TYPES.iter().map(|t| (*t, *t == kind)).collect(),
        }
    }

    pub fn from_form(zone: &str, edit: Option<usize>, f: &RecordForm) -> FormView {
        let mut v = FormView::new(zone, f.kind.trim());
        if let Some(i) = edit {
            v.title = "Edit record";
            v.action = format!("/zones/{zone}/records/{i}");
            v.submit = "Save changes";
            v.editing = true;
        }
        v.name = f.name.clone();
        v.value = f.value.clone();
        v.ttl = f.ttl.clone();
        v.note = f.note.clone();
        v
    }
}
