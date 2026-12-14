pub struct Chip {
    pub label: String,
    pub href: String,
    pub on: bool,
}

impl Chip {
    /// The query string that keeps the search text and the type filter, or nothing.
    pub fn query_string(q: &str, kind: &str) -> String {
        let pairs: Vec<(&str, &str)> = [("q", q), ("type", kind)]
            .into_iter()
            .filter(|(_, v)| !v.is_empty())
            .collect();
        if pairs.is_empty() {
            String::new()
        } else {
            format!(
                "?{}",
                serde_urlencoded::to_string(pairs).unwrap_or_default()
            )
        }
    }
}
