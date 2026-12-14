use super::UpView;

pub struct Group {
    /// `default`, or the zone name: what the forms post back.
    pub id: String,
    pub title: String,
    pub kind: String,
    pub removable: bool,
    pub ups: Vec<UpView>,
}
