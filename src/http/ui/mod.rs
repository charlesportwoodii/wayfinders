//! The web UI: shell, login, assets. It shares the HTTPS port with DoH.

mod app_state;
mod assets;
mod auth;
mod common;
mod forwards;
mod headers;
mod history;
mod home;
mod names;
mod overrides;
mod shell;
mod shell_problem;
mod status;
mod tokens;
mod zones;

use std::sync::Arc;

use axum::Router;
use axum::middleware;

use assets::Asset;
use forwards::ForwardsPage;
use headers::UiHeaders;
use history::HistoryPage;
use home::HomePage;
use overrides::OverridesPage;
use status::StatusPage;
use tokens::TokensPage;
use zones::ZonesPage;

use auth::{AuthPage, Authed, CsrfForm};
use common::{Banner, Confirm, PageRenderer};
use shell::Shell;
use shell_problem::ShellProblem;

pub use app_state::{AppState, Shared};
pub use auth::{Auth, Password};
pub use names::NameInput;
pub(crate) use zones::RecordKind;

pub struct UiApp;

impl UiApp {
    /// The UI routes. Merge this with the DoH router.
    pub fn router(state: AppState) -> Router {
        Router::new()
            .merge(HomePage::routes())
            .merge(AuthPage::routes())
            .merge(ZonesPage::routes())
            .merge(OverridesPage::routes())
            .merge(ForwardsPage::routes())
            .merge(HistoryPage::routes())
            .merge(StatusPage::routes())
            .merge(TokensPage::routes())
            .merge(Asset::routes())
            .layer(middleware::from_fn(UiHeaders::apply))
            .with_state(Arc::new(state))
    }
}
