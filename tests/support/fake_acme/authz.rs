/// One authorization and its single dns-01 challenge.
#[derive(Clone)]
pub struct Authz {
    pub name: String,
    pub token: String,
    pub kid: String,
    /// "pending", "valid" or "invalid"
    pub status: String,
}
