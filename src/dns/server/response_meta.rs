use hickory_proto::op::Metadata;

use crate::dns::Resolution;

/// The header of a reply.
pub(crate) struct ResponseMeta;

impl ResponseMeta {
    /// Header of the reply to `request` carrying `res`. Shared with the DoH front door.
    pub(crate) fn for_reply(request: &Metadata, res: &Resolution) -> Metadata {
        let mut meta = Metadata::response_from_request(request);
        meta.response_code = res.rcode;
        meta.authoritative = res.authoritative;
        meta.recursion_available = true;
        meta
    }
}
