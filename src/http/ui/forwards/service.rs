use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};

use super::forms::SaveForm;
use super::view::{FormView, ForwardsView, Group, UpView};
use super::{Loaded, ZoneLabel};
use crate::config::SharedConfig;
use crate::http::ui::{Authed, Banner, PageRenderer, Shared, Shell};
use crate::store::SaveOutcome;
use crate::validate::Issue;

pub struct ForwardsPageService {
    state: Shared,
}

impl ForwardsPageService {
    pub fn new(state: Shared) -> ForwardsPageService {
        ForwardsPageService { state }
    }

    /// What this node is serving now.
    fn serving(&self) -> SharedConfig {
        self.state.snapshot.load().shared.clone()
    }

    async fn load(&self) -> Result<Loaded, Box<(StatusCode, Banner)>> {
        match self.state.writer.read("shared.hcl").await {
            // Nothing saved yet: start from what this node is serving.
            Ok(None) => Ok(Loaded {
                shared: self.serving(),
                index: 0,
                unreadable: None,
            }),
            Ok(Some((bytes, index))) => {
                let parsed = std::str::from_utf8(&bytes)
                    .map_err(|e| e.to_string())
                    .and_then(|t| SharedConfig::parse(t).map_err(|e| e.to_string()));
                Ok(match parsed {
                    Ok(shared) => Loaded {
                        shared,
                        index,
                        unreadable: None,
                    },
                    Err(e) => Loaded {
                        shared: self.serving(),
                        index,
                        unreadable: Some(e),
                    },
                })
            }
            Err(e) => Err(Box::new(Banner::from_write_error(&e))),
        }
    }

    fn page(
        &self,
        authed: &Authed,
        status: StatusCode,
        l: &Loaded,
        banner: Option<Banner>,
        form: FormView,
    ) -> Response {
        let health = self.state.pools.health();
        let mut groups: Vec<Group> = l
            .shared
            .forwards
            .iter()
            .map(|z| Group {
                id: ZoneLabel::of(z),
                title: ZoneLabel::of(z),
                kind: format!("Forward zone for *.{}", ZoneLabel::of(z)),
                removable: true,
                ups: UpView::list(&z.upstreams, &health),
            })
            .collect();
        groups.push(Group {
            id: ZoneLabel::DEFAULT.into(),
            title: "Everything else".into(),
            kind: "Default upstream".into(),
            removable: false,
            ups: UpView::list(&l.shared.default_upstreams, &health),
        });
        let banner = banner.or_else(|| {
            l.unreadable.as_ref().map(|e| {
                Banner::bad(
                    "The stored forwarding settings can't be read.",
                    format!("{e}. Saving replaces them; the old text stays in History."),
                )
            })
        });
        PageRenderer::render(
            status,
            ForwardsView {
                title: "forwarding",
                shell: Shell::new(&self.state, authed, "forwards"),
                index: l.index,
                groups,
                max_ttl: l.shared.cache.max_ttl,
                size: l.shared.cache.size,
                banner,
                form,
            },
        )
    }

    fn failed(&self, authed: &Authed, f: (StatusCode, Banner)) -> Response {
        let l = Loaded {
            shared: self.serving(),
            index: 0,
            unreadable: None,
        };
        self.page(authed, f.0, &l, Some(f.1), FormView::default())
    }

    pub async fn show(&self, authed: &Authed) -> Response {
        match self.load().await {
            Ok(l) => self.page(authed, StatusCode::OK, &l, None, FormView::default()),
            Err(f) => self.failed(authed, *f),
        }
    }

    pub async fn save(&self, authed: &Authed, f: SaveForm) -> Response {
        let l = match self.load().await {
            Ok(l) => l,
            Err(e) => return self.failed(authed, *e),
        };
        if f.index != l.index {
            return self.conflict(authed).await;
        }
        let form = FormView {
            name: f.name.clone(),
            address: f.address.clone(),
            protocol: f.protocol.clone(),
            tls_name: f.tls_name.clone(),
        };
        let refuse = |msg: String| {
            self.page(
                authed,
                StatusCode::UNPROCESSABLE_ENTITY,
                &l,
                Some(Banner::bad("Not saved.", msg)),
                form.clone(),
            )
        };
        let mut next = l.shared.clone();
        if let Err(m) = f.apply(&mut next) {
            return refuse(m);
        }
        match self.state.writer.save_shared(&next, l.index).await {
            Ok(SaveOutcome::Saved { .. }) => Redirect::to("/forwards").into_response(),
            Ok(SaveOutcome::Conflict { .. }) => self.conflict(authed).await,
            Ok(SaveOutcome::Invalid(issues)) => refuse(Issue::text_of(&issues)),
            Ok(SaveOutcome::NeedsBulkConfirm { .. }) => self.page(
                authed,
                StatusCode::INTERNAL_SERVER_ERROR,
                &l,
                Some(Banner::bad(
                    "Not saved.",
                    "Unexpected answer from the writer.",
                )),
                form,
            ),
            Err(e) => {
                let (status, banner) = Banner::from_write_error(&e);
                self.page(authed, status, &l, Some(banner), form)
            }
        }
    }

    /// The current settings, read again, with the conflict banner.
    async fn conflict(&self, authed: &Authed) -> Response {
        match self.load().await {
            Ok(l) => self.page(
                authed,
                StatusCode::CONFLICT,
                &l,
                Some(Banner::conflict("page", "/forwards".into(), "Reload")),
                FormView::default(),
            ),
            Err(f) => self.failed(authed, *f),
        }
    }
}
