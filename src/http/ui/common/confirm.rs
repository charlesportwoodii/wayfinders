/// A button that posts again with `fields` to go through with a held change.
pub struct Confirm {
    pub action: String,
    pub label: &'static str,
    pub fields: Vec<(String, String)>,
}
