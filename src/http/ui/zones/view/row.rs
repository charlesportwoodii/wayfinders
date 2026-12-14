use hickory_proto::rr::Name;

pub struct Row {
    pub idx: Option<usize>,
    pub cls: String,
    pub kind: String,
    pub name: String,
    pub value: String,
    pub ttl: String,
    pub note: String,
}

impl Row {
    /// The name as shown in the table: `@` for the origin, else relative to it.
    pub fn relative(name: &Name, origin: &Name) -> String {
        if name == origin {
            return "@".into();
        }
        let n = name.to_ascii();
        let o = origin.to_ascii();
        n.strip_suffix(&format!(".{o}")).unwrap_or(&n).to_string()
    }
}
