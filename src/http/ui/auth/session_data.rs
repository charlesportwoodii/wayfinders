use tokio::time::Instant;

pub(super) struct SessionData {
    pub csrf: String,
    pub expires: Instant,
}
