use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};

use super::Loaded;
use super::forms::{SaveForm, ShowQuery};
use super::view::{FormView, OverridesView, Row};
use crate::http::ui::{Authed, Banner, Confirm, PageRenderer, Shared, Shell};
use crate::overrides::Overrides;
use crate::store::SaveOutcome;
use crate::validate::Issue;

pub struct OverridesPageService {
    state: Shared,
}

impl OverridesPageService {
    pub fn new(state: Shared) -> OverridesPageService {
        OverridesPageService { state }
    }

    async fn load(&self) -> Result<Loaded, Box<(StatusCode, Banner)>> {
        match self.state.writer.read("overrides").await {
            Ok(None) => Ok(Loaded {
                overrides: Overrides::default(),
                index: 0,
                unreadable: None,
            }),
            Ok(Some((bytes, index))) => {
                let parsed = std::str::from_utf8(&bytes)
                    .map_err(|e| e.to_string())
                    .and_then(|t| Overrides::parse(t).map_err(|e| e.to_string()));
                Ok(match parsed {
                    Ok(overrides) => Loaded {
                        overrides,
                        index,
                        unreadable: None,
                    },
                    Err(e) => Loaded {
                        overrides: Overrides::default(),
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
        let rows = l
            .overrides
            .entries
            .iter()
            .enumerate()
            .map(|(idx, e)| Row::of(idx, e))
            .collect();
        let banner = banner.or_else(|| {
            l.unreadable.as_ref().map(|e| {
                Banner::bad(
                    "The stored overrides can't be read.",
                    format!("{e}. Saving replaces them; the old text stays in History."),
                )
            })
        });
        PageRenderer::render(
            status,
            OverridesView {
                title: "overrides",
                shell: Shell::new(&self.state, authed, "overrides"),
                index: l.index,
                rows,
                banner,
                form,
            },
        )
    }

    fn failed(&self, authed: &Authed, f: (StatusCode, Banner)) -> Response {
        let (status, banner) = f;
        self.page(
            authed,
            status,
            &Loaded {
                overrides: Overrides::default(),
                index: 0,
                unreadable: None,
            },
            Some(banner),
            FormView::default(),
        )
    }

    pub async fn show(&self, authed: &Authed, q: ShowQuery) -> Response {
        let l = match self.load().await {
            Ok(l) => l,
            Err(f) => return self.failed(authed, *f),
        };
        let form = q
            .edit
            .and_then(|i| l.overrides.entries.get(i).map(|e| (i, e)))
            .map(|(i, e)| FormView::editing(i, e))
            .unwrap_or_default();
        self.page(authed, StatusCode::OK, &l, None, form)
    }

    pub async fn save(&self, authed: &Authed, f: SaveForm) -> Response {
        let l = match self.load().await {
            Ok(l) => l,
            Err(failed_load) => return self.failed(authed, *failed_load),
        };
        let form = FormView {
            editing: (f.action == "edit").then_some(f.row),
            host: f.host.clone(),
            ip: f.ip.clone(),
            note: f.note.clone(),
        };
        if f.index != l.index {
            return self.conflict(authed).await;
        }
        let invalid = |msg: String| {
            self.page(
                authed,
                StatusCode::UNPROCESSABLE_ENTITY,
                &l,
                Some(Banner::bad("Not saved.", msg)),
                form.clone(),
            )
        };
        let mut next = l.overrides.clone();
        let missing = || "That override no longer exists.".to_string();
        match f.action.as_str() {
            "add" => match f.entry() {
                Ok(e) => next.entries.push(e),
                Err(m) => return invalid(m),
            },
            "edit" => match f.entry() {
                Ok(e) => match next.entries.get_mut(f.row) {
                    Some(slot) => *slot = e,
                    None => return invalid(missing()),
                },
                Err(m) => return invalid(m),
            },
            "delete" => {
                if f.row >= next.entries.len() {
                    return invalid(missing());
                }
                next.entries.remove(f.row);
            }
            "clear" => next.entries.clear(),
            other => return invalid(format!("`{other}` is not something this page does")),
        }
        match self
            .state
            .writer
            .save_overrides(&next, l.index, f.confirm == "yes")
            .await
        {
            Ok(SaveOutcome::Saved { .. }) => Redirect::to("/overrides").into_response(),
            Ok(SaveOutcome::Conflict { .. }) => self.conflict(authed).await,
            Ok(SaveOutcome::NeedsBulkConfirm { removed, .. }) => {
                let strong = match removed {
                    1 => "Remove the only override?".to_string(),
                    n => format!("Clear all {n} overrides?"),
                };
                let mut fields = vec![
                    ("action".to_string(), f.action.clone()),
                    ("index".into(), l.index.to_string()),
                    ("confirm".into(), "yes".into()),
                ];
                if f.action == "delete" {
                    fields.push(("row".into(), f.row.to_string()));
                }
                let banner = Banner::confirm(
                    strong,
                    "The list would be empty, and every override stops answering. A copy stays in History."
                        .into(),
                    Confirm {
                        action: "/overrides".into(),
                        label: "Remove them",
                        fields,
                    },
                );
                self.page(
                    authed,
                    StatusCode::OK,
                    &l,
                    Some(banner),
                    FormView::default(),
                )
            }
            Ok(SaveOutcome::Invalid(issues)) => self.page(
                authed,
                StatusCode::UNPROCESSABLE_ENTITY,
                &l,
                Some(Banner::bad("Not saved.", Issue::text_of(&issues))),
                form,
            ),
            Err(e) => {
                let (status, banner) = Banner::from_write_error(&e);
                self.page(authed, status, &l, Some(banner), form)
            }
        }
    }

    /// The current list, read again, with the conflict banner.
    async fn conflict(&self, authed: &Authed) -> Response {
        match self.load().await {
            Ok(l) => self.page(
                authed,
                StatusCode::CONFLICT,
                &l,
                Some(Banner::conflict("list", "/overrides".into(), "Reload")),
                FormView::default(),
            ),
            Err(f) => self.failed(authed, *f),
        }
    }
}
