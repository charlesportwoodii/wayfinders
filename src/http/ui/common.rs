//! Pieces every page shares: the message banner, the error mapping for failed saves, and the
//! render helper.

use askama::Template;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};

use crate::consul::ConsulError;
use crate::store::write::WriteError;
use crate::validate::{Issue, Severity};

pub struct Banner {
    pub class: &'static str,
    pub strong: String,
    pub text: String,
    pub reload: Option<Reload>,
    pub confirm: Option<Confirm>,
}

pub struct Reload {
    pub href: String,
    pub label: &'static str,
}

/// A button that posts again with `fields` to go through with a held change.
pub struct Confirm {
    pub action: String,
    pub label: &'static str,
    pub fields: Vec<(String, String)>,
}

impl Banner {
    pub fn bad(strong: impl Into<String>, text: impl Into<String>) -> Banner {
        Banner {
            class: "bad",
            strong: strong.into(),
            text: text.into(),
            reload: None,
            confirm: None,
        }
    }

    /// Another writer got in first. `noun` is what changed, `href` shows the current version.
    pub fn conflict(noun: &str, href: String, label: &'static str) -> Banner {
        Banner {
            class: "warn",
            strong: format!("This {noun} changed on another node while you were editing."),
            text: "Your edit was not saved. Nothing was overwritten.".into(),
            reload: Some(Reload { href, label }),
            confirm: None,
        }
    }

    pub fn confirm(strong: String, text: String, confirm: Confirm) -> Banner {
        Banner {
            class: "warn",
            strong,
            text,
            reload: None,
            confirm: Some(confirm),
        }
    }
}

pub fn render(status: StatusCode, page: impl Template) -> Response {
    match page.render() {
        Ok(html) => (status, Html(html)).into_response(),
        Err(e) => {
            tracing::error!("page: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// A message for a failed Consul call, and the status to send.
pub fn write_failure(e: &WriteError) -> (StatusCode, Banner) {
    match e {
        WriteError::Consul(ConsulError::Denied(_)) => (
            StatusCode::BAD_GATEWAY,
            Banner::bad("Consul rejected the access token.", ""),
        ),
        WriteError::Consul(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Banner::bad(
                "Consul can't be reached. DNS keeps working; editing is paused.",
                "",
            ),
        ),
        WriteError::Bad(m) => {
            tracing::error!("write refused: {m}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Banner::bad("The save failed.", m.clone()),
            )
        }
    }
}

/// The blocking issues of a refused save, as one sentence list.
pub fn issue_text(issues: &[Issue]) -> String {
    issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .map(|i| i.message.as_str())
        .collect::<Vec<_>>()
        .join(". ")
}
