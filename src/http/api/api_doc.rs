use utoipa::OpenApi;

use super::BearerScheme;
use super::{overrides, routes, zones};

/// The OpenAPI document served at `/api/openapi.json`.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Wayfinder API",
        description = "Zones and overrides of a Wayfinder DNS cluster. Bodies follow Cloudflare's v4 API: every reply is {success, errors, messages, result, result_info}. Record ids are computed from name, type and content, so a changed record gets a new id. Writes take If-Match with the modify_index; without it a lost race is retried up to 3 times. Error codes: 1000 bad JSON, 1001 validation, 1002 not found, 1003 conflict, 1004 confirm needed, 1005 precondition failed, 1006 Consul unavailable, 1007 unauthenticated, 1008 forbidden, 1009 internal."
    ),
    paths(
        routes::verify,
        zones::routes::list,
        zones::routes::create,
        zones::routes::get,
        zones::routes::patch,
        zones::routes::records,
        zones::routes::post_record,
        zones::routes::batch,
        zones::routes::get_record,
        zones::routes::patch_record,
        zones::routes::put_record,
        zones::routes::delete_record,
        overrides::routes::list,
        overrides::routes::post,
        overrides::routes::batch,
        overrides::routes::get,
        overrides::routes::patch,
        overrides::routes::put,
        overrides::routes::delete,
    ),
    modifiers(&BearerScheme)
)]
pub struct ApiDoc;
