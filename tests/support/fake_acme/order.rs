/// One order and the authorizations it holds (indexes into the authz list).
#[derive(Clone)]
pub struct Order {
    pub names: Vec<String>,
    pub authz: Vec<usize>,
    /// "pending", "ready", "valid" or "invalid"
    pub status: String,
    pub chain: Option<String>,
}
