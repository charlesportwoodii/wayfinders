use std::sync::Mutex;

use rcgen::{Issuer, KeyPair};

use super::super::fake_cloudflare::TxtLookup;
use super::state::State;

pub struct Shared {
    pub state: Mutex<State>,
    pub txt: TxtLookup,
    pub ca: Issuer<'static, KeyPair>,
    pub ca_pem: String,
}
