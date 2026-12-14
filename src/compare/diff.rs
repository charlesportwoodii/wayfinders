use hickory_proto::rr::RecordType;

/// One question the two servers answer differently. `a` and `b` are sorted lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub name: String,
    pub rtype: RecordType,
    pub a: Vec<String>,
    pub b: Vec<String>,
}

impl Diff {
    /// Plain text for one difference.
    pub fn render(&self) -> String {
        let mut out = format!("{} {}\n", self.name, self.rtype);
        for (label, lines) in [("a", &self.a), ("b", &self.b)] {
            if lines.is_empty() {
                out.push_str(&format!("  {label}: (no records)\n"));
            }
            for line in lines {
                out.push_str(&format!("  {label}: {line}\n"));
            }
        }
        out
    }
}
