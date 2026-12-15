use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

use super::entry::Entry;
use super::session::Session;

#[derive(Default)]
pub struct Inner {
    pub data: BTreeMap<String, Entry>,
    pub index: u64,
    pub tokens: Vec<Option<String>>,
    pub required_token: Option<String>,
    pub sessions: HashMap<String, Session>,
    pub session_creates: u64,
    pub before_acquire: Option<(String, Vec<u8>)>,
}

impl Inner {
    /// End the sessions that `ended` picks and release their locks. `true` when a lock was released.
    pub fn end_sessions(&mut self, ended: impl Fn(&str, &Session) -> bool) -> bool {
        let gone: Vec<String> = self
            .sessions
            .iter()
            .filter(|(id, s)| ended(id, s))
            .map(|(id, _)| id.clone())
            .collect();
        if gone.is_empty() {
            return false;
        }
        for id in &gone {
            self.sessions.remove(id);
        }
        let next = self.index + 1;
        let mut released = false;
        for e in self.data.values_mut() {
            if e.session.as_ref().is_some_and(|s| gone.contains(s)) {
                e.session = None;
                e.modify_index = next;
                released = true;
            }
        }
        released
    }

    pub fn end_expired(&mut self) -> bool {
        let now = Instant::now();
        self.end_sessions(|_, s| s.expired(now))
    }
}
