use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};

use super::forms::TokenForm;
use super::view::{MintedView, Row, TokensView};
use crate::errors::{TokenError, WriteError};
use crate::http::ui::{Authed, Banner, Confirm, PageRenderer, Shared, Shell};
use crate::tokens::{Minted, Scope, StoredToken};

pub struct TokensPageService {
    state: Shared,
}

impl TokensPageService {
    pub fn new(state: Shared) -> TokensPageService {
        TokensPageService { state }
    }

    pub async fn show(&self, authed: &Authed) -> Response {
        self.page(authed, StatusCode::OK, None, TokenForm::default())
            .await
    }

    pub async fn act(&self, authed: &Authed, f: TokenForm) -> Response {
        match f.action.as_str() {
            "mint" => self.mint(authed, f).await,
            "rotate" => self.rotate(authed, f).await,
            "revoke" => self.revoke(authed, f).await,
            other => {
                let banner = Banner::bad(
                    "Not done.",
                    format!("`{other}` is not something this page does"),
                );
                self.page(authed, StatusCode::UNPROCESSABLE_ENTITY, Some(banner), f)
                    .await
            }
        }
    }

    async fn mint(&self, authed: &Authed, f: TokenForm) -> Response {
        let scopes = match f.scopes() {
            Ok(s) => s,
            Err(m) => {
                let banner = Banner::bad("Not minted.", m);
                return self
                    .page(authed, StatusCode::UNPROCESSABLE_ENTITY, Some(banner), f)
                    .await;
            }
        };
        let known = self.state.snapshot.load();
        let missing: Vec<String> = scopes
            .scopes()
            .iter()
            .filter_map(|s| match s {
                Scope::Zone(_, n) if !known.zones.contains_key(n) => {
                    Some(n.to_ascii().trim_end_matches('.').to_string())
                }
                _ => None,
            })
            .collect();
        if !missing.is_empty() {
            let banner = Banner::bad(
                "Not minted.",
                format!("No zone named {} on this cluster.", missing.join(", ")),
            );
            return self
                .page(authed, StatusCode::UNPROCESSABLE_ENTITY, Some(banner), f)
                .await;
        }
        match self.state.token_writer.mint(&f.name, &scopes).await {
            Ok(m) => self.minted(authed, f.name.trim().to_string(), m, false),
            Err(e) => self.failed(authed, e, f).await,
        }
    }

    async fn rotate(&self, authed: &Authed, f: TokenForm) -> Response {
        let name = self
            .stored()
            .await
            .ok()
            .and_then(|all| all.into_iter().find(|(id, _)| *id == f.id))
            .map(|(_, t)| t.name)
            .unwrap_or_else(|| f.id.clone());
        match self.state.token_writer.rotate(&f.id).await {
            Ok(m) => self.minted(authed, name, m, true),
            Err(e) => self.failed(authed, e, TokenForm::default()).await,
        }
    }

    async fn revoke(&self, authed: &Authed, f: TokenForm) -> Response {
        if f.confirm != "yes" {
            let banner = Banner::confirm(
                format!("Revoke token {}?", f.id),
                "Every agent that uses it gets 401 from the next sync on.".into(),
                Confirm {
                    action: "/tokens".into(),
                    label: "Revoke",
                    fields: vec![
                        ("action".into(), "revoke".into()),
                        ("id".into(), f.id.clone()),
                        ("confirm".into(), "yes".into()),
                    ],
                },
            );
            return self
                .page(authed, StatusCode::OK, Some(banner), TokenForm::default())
                .await;
        }
        match self.state.token_writer.revoke(&f.id).await {
            Ok(_) => Redirect::to("/tokens").into_response(),
            Err(e) => self.failed(authed, e, TokenForm::default()).await,
        }
    }

    fn minted(&self, authed: &Authed, name: String, m: Minted, rotated: bool) -> Response {
        PageRenderer::render(
            StatusCode::OK,
            MintedView {
                title: "API tokens",
                shell: Shell::new(&self.state, authed, "tokens"),
                name,
                token: m.token,
                rotated,
            },
        )
    }

    async fn failed(&self, authed: &Authed, e: TokenError, form: TokenForm) -> Response {
        let (status, banner) = match e {
            TokenError::Consul(c) => Banner::from_write_error(&WriteError::Consul(c)),
            TokenError::UnknownId(id) => (
                StatusCode::NOT_FOUND,
                Banner::bad("No such token.", format!("Token {id} is already gone.")),
            ),
            TokenError::Invalid(m) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Banner::bad("Not minted.", m),
            ),
            TokenError::Conflict => (
                StatusCode::CONFLICT,
                Banner::bad("Not done.", "The token changed on another node. Try again."),
            ),
            TokenError::Random => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Banner::bad("Not minted.", "The system random source failed."),
            ),
        };
        self.page(authed, status, Some(banner), form).await
    }

    /// Every token in Consul, by id.
    async fn stored(&self) -> Result<Vec<(String, StoredToken)>, WriteError> {
        let all = self.state.writer.list("tokens/").await?;
        Ok(all
            .into_iter()
            .filter_map(|(key, value)| {
                let id = key.strip_prefix("tokens/")?.to_string();
                serde_json::from_slice(&value).ok().map(|t| (id, t))
            })
            .collect())
    }

    async fn page(
        &self,
        authed: &Authed,
        status: StatusCode,
        banner: Option<Banner>,
        form: TokenForm,
    ) -> Response {
        let (rows, banner) = match self.stored().await {
            Ok(all) => {
                let mut used = self.state.cluster.token_last_used().await;
                for (id, at) in self.state.tokens.last_used() {
                    let slot = used.entry(id).or_insert(0);
                    *slot = (*slot).max(at);
                }
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let mut rows: Vec<Row> = all
                    .into_iter()
                    .map(|(id, t)| {
                        let at = used.get(&id).copied();
                        Row::of(id, &t, at, now)
                    })
                    .collect();
                rows.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
                (rows, banner)
            }
            Err(e) => (Vec::new(), banner.or(Some(Banner::from_write_error(&e).1))),
        };
        PageRenderer::render(
            status,
            TokensView {
                title: "API tokens",
                shell: Shell::new(&self.state, authed, "tokens"),
                rows,
                banner,
                form,
            },
        )
    }
}
