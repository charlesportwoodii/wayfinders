//! API tokens page: mint a token with its scopes, see its secret once, rotate or revoke it.

mod forms;
mod routes;
mod service;
mod view;

use axum::Router;
use axum::routing::get;

use super::Shared;
use service::TokensPageService;

pub struct TokensPage;

impl TokensPage {
    pub fn routes() -> Router<Shared> {
        Router::new().route("/tokens", get(routes::show).post(routes::act))
    }
}
