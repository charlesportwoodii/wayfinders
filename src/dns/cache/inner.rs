use hickory_proto::rr::{DNSClass, Name, RecordType};
use lru::LruCache;

use super::entry::Entry;

pub(super) type Key = (Name, RecordType, DNSClass);

pub(super) struct Inner {
    pub(super) lru: LruCache<Key, Entry>,
    pub(super) max_ttl: u32,
}
