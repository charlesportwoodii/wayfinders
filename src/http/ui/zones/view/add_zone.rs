use crate::http::ui::zones::forms::ZoneForm;

#[derive(Default)]
pub struct AddZone {
    pub name: String,
    pub mname: String,
    pub rname: String,
}

impl AddZone {
    /// The create form as the person left it.
    pub fn of(f: &ZoneForm) -> AddZone {
        AddZone {
            name: f.name.clone(),
            mname: f.mname.clone(),
            rname: f.rname.clone(),
        }
    }
}
