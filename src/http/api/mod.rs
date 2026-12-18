//! The REST API under `/api/v1`: bearer tokens with scopes, Cloudflare v4 shaped bodies.

mod api_doc;
mod api_json;
mod api_message;
mod api_query;
mod api_source;
mod api_state;
pub mod batch;
mod bearer;
mod bearer_scheme;
mod confirm_query;
mod envelope;
mod fail_limiter;
mod if_match;
pub mod overrides;
mod paging;
pub mod records;
mod result_info;
pub(crate) mod routes;
mod token_view;
pub mod zones;

use std::sync::Arc;

use axum::routing::get;
use axum::{Router, middleware};

pub use api_doc::ApiDoc;
pub use api_json::ApiJson;
pub use api_message::ApiMessage;
pub use api_query::ApiQuery;
pub use api_source::ApiSource;
pub use api_state::ApiState;
pub use bearer::Bearer;
pub use bearer_scheme::BearerScheme;
pub use confirm_query::ConfirmQuery;
pub use envelope::Envelope;
pub use fail_limiter::FailLimiter;
pub use if_match::IfMatch;
pub use paging::Paging;
pub use result_info::ResultInfo;
pub use token_view::TokenView;

pub struct ApiApp;

impl ApiApp {
    pub const BASE: &'static str = "/api/v1";

    /// The API routes. Merge this with the DoH and UI routers.
    pub fn router(state: Arc<ApiState>) -> Router {
        let v1 = Router::new()
            .route("/user/tokens/verify", get(routes::verify))
            .merge(zones::ZonesApi::routes())
            .merge(overrides::OverridesApi::routes())
            .method_not_allowed_fallback(routes::wrong_method)
            .fallback(routes::not_found)
            .layer(middleware::from_fn_with_state(
                state.clone(),
                routes::require_token,
            ))
            .layer(middleware::from_fn_with_state(
                state.clone(),
                routes::count_request,
            ));
        Router::new()
            .route("/api/openapi.json", get(routes::openapi))
            .nest(Self::BASE, v1)
            .with_state(state)
    }
}
