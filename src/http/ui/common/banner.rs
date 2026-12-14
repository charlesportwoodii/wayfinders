use axum::http::StatusCode;

use super::{Confirm, Reload};
use crate::errors::{ConsulError, WriteError};

pub struct Banner {
    pub class: &'static str,
    pub strong: String,
    pub text: String,
    pub reload: Option<Reload>,
    pub confirm: Option<Confirm>,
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

    /// A message for a failed Consul call, and the status to send.
    pub fn from_write_error(e: &WriteError) -> (StatusCode, Banner) {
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
                curia::error!("write refused", { "detail": m.clone() });
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Banner::bad("The save failed.", m.clone()),
                )
            }
        }
    }
}
