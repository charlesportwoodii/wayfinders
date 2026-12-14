use axum::Router;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::routing::get;

use super::Shared;

const ASSET_CACHE: &str = "public, max-age=31536000, immutable";

pub struct Asset {
    path: &'static str,
    content_type: &'static str,
    bytes: &'static [u8],
}

macro_rules! asset {
    ($path:literal, $ct:literal, $file:literal) => {
        Asset {
            path: $path,
            content_type: $ct,
            bytes: include_bytes!(concat!("../../../assets/", $file)),
        }
    };
}

static ASSETS: &[Asset] = &[
    asset!("/assets/style.css", "text/css; charset=utf-8", "style.css"),
    asset!(
        "/assets/htmx.min.js",
        "text/javascript; charset=utf-8",
        "htmx.min.js"
    ),
    asset!(
        "/assets/fonts/Inter-Regular.woff2",
        "font/woff2",
        "fonts/Inter-Regular.woff2"
    ),
    asset!(
        "/assets/fonts/Inter-Medium.woff2",
        "font/woff2",
        "fonts/Inter-Medium.woff2"
    ),
    asset!(
        "/assets/fonts/Inter-SemiBold.woff2",
        "font/woff2",
        "fonts/Inter-SemiBold.woff2"
    ),
    asset!(
        "/assets/fonts/Inter-Bold.woff2",
        "font/woff2",
        "fonts/Inter-Bold.woff2"
    ),
    asset!(
        "/assets/fonts/JetBrainsMono-Regular.woff2",
        "font/woff2",
        "fonts/JetBrainsMono-Regular.woff2"
    ),
    asset!(
        "/assets/fonts/JetBrainsMono-Medium.woff2",
        "font/woff2",
        "fonts/JetBrainsMono-Medium.woff2"
    ),
];

impl Asset {
    pub fn routes() -> Router<Shared> {
        ASSETS.iter().fold(Router::new(), |router, a| {
            router.route(
                a.path,
                get(move || async move {
                    (
                        [(CONTENT_TYPE, a.content_type), (CACHE_CONTROL, ASSET_CACHE)],
                        a.bytes,
                    )
                }),
            )
        })
    }
}
