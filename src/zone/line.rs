/// One logical line of zone text: parentheses joined, comment split off.
pub(super) struct Line {
    pub(super) tokens: Vec<String>,
    pub(super) comment: Option<String>,
    /// The first physical line starts with white space (owner name omitted).
    pub(super) blank_owner: bool,
    /// First physical line, trimmed, comment included.
    pub(super) text: String,
    pub(super) multi_line: bool,
}
