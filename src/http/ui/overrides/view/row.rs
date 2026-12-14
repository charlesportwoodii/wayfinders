use crate::overrides::OverrideEntry;

pub struct Row {
    pub idx: usize,
    pub dot: &'static str,
    pub name: String,
    pub answer: String,
    pub cls: &'static str,
    pub note: String,
}

impl Row {
    /// The row of the table for the entry at `idx`.
    pub fn of(idx: usize, e: &OverrideEntry) -> Row {
        let blocked = e.ip.is_unspecified();
        Row {
            idx,
            dot: if blocked { "dot bad" } else { "dot" },
            name: Self::names_text(e).replace(' ', ", "),
            answer: if blocked {
                format!("Blocked ({})", e.ip)
            } else {
                e.ip.to_string()
            },
            cls: if blocked { "pill bad" } else { "mono" },
            note: e.note.clone().unwrap_or_default(),
        }
    }

    /// The names of an entry, space separated.
    pub fn names_text(e: &OverrideEntry) -> String {
        e.names
            .iter()
            .map(|n| n.to_ascii())
            .collect::<Vec<_>>()
            .join(" ")
    }
}
