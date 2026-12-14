//! History: the earlier versions of each item, a line diff against the live one, and restore.
//! A restore is a normal save with the live key's ModifyIndex, so it gets its own history entry.

mod forms;
mod item_key;
mod line_diff;
mod routes;
mod service;
mod version_time;
mod view;

use axum::Router;
use axum::routing::{get, post};

use super::Shared;
use item_key::ItemKey;
use line_diff::LineDiff;
use service::HistoryPageService;
use version_time::VersionTime;

pub struct HistoryPage;

impl HistoryPage {
    pub fn routes() -> Router<Shared> {
        Router::new()
            .route("/history", get(routes::index))
            .route("/history/{key}", get(routes::show))
            .route("/history/{key}/restore", post(routes::restore))
    }
}
