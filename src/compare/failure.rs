use hickory_proto::rr::RecordType;

/// A question one of the servers could not answer (no reply, or a socket error).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub name: String,
    pub rtype: RecordType,
    /// `a` or `b`.
    pub server: &'static str,
    pub error: String,
}

impl Failure {
    pub fn render(&self) -> String {
        format!(
            "{} {}: server {}: {}",
            self.name, self.rtype, self.server, self.error
        )
    }
}
