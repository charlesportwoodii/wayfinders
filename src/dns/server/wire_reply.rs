/// A DNS reply in wire format, with the lowest TTL in it for HTTP caching.
pub(crate) struct WireReply {
    pub(crate) bytes: Vec<u8>,
    pub(crate) max_age: u32,
}
