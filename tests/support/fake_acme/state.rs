use std::collections::HashMap;

use serde_json::Value;

use super::authz::Authz;
use super::order::Order;

#[derive(Default)]
pub struct State {
    pub base: String,
    pub nonce: u64,
    /// kid -> account JWK
    pub accounts: HashMap<String, Value>,
    pub new_account_calls: usize,
    pub orders: Vec<Order>,
    pub authz: Vec<Authz>,
}
