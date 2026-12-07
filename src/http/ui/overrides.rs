//! Overrides page: a table of fixed name -> address answers. Every form carries the KV
//! ModifyIndex it was rendered from; the writer refuses a save made from an older one.

use askama::Template;
use axum::Router;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use serde::Deserialize;

use super::auth::{Authed, CsrfForm};
use super::common::{Banner, Confirm, issue_text, render, write_failure};
use super::{AppState, Shared, Shell};
use crate::overrides::Overrides;
use crate::store::write::SaveOutcome;

pub fn routes() -> Router<Shared> {
    Router::new().route("/overrides", get(show).post(save))
}

struct Row {
    idx: usize,
    dot: &'static str,
    name: String,
    answer: String,
    cls: &'static str,
    note: String,
}

#[derive(Clone, Default)]
struct FormView {
    editing: Option<usize>,
    host: String,
    ip: String,
    note: String,
}

#[derive(Template)]
#[template(path = "overrides.html")]
struct OverridesPage {
    title: &'static str,
    shell: Shell,
    index: u64,
    rows: Vec<Row>,
    banner: Option<Banner>,
    form: FormView,
}

struct Loaded {
    overrides: Overrides,
    index: u64,
    /// Set when the stored text can't be read; the table then starts empty.
    unreadable: Option<String>,
}

async fn load(st: &AppState) -> Result<Loaded, Box<(StatusCode, Banner)>> {
    match st.writer.read("overrides").await {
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
        Err(e) => Err(Box::new(write_failure(&e))),
    }
}

fn names_text(e: &crate::overrides::OverrideEntry) -> String {
    e.names
        .iter()
        .map(|n| n.to_ascii())
        .collect::<Vec<_>>()
        .join(" ")
}

fn page(
    st: &AppState,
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
        .map(|(idx, e)| {
            let blocked = e.ip.is_unspecified();
            Row {
                idx,
                dot: if blocked { "dot bad" } else { "dot" },
                name: names_text(e).replace(' ', ", "),
                answer: if blocked {
                    format!("Blocked ({})", e.ip)
                } else {
                    e.ip.to_string()
                },
                cls: if blocked { "pill bad" } else { "mono" },
                note: e.note.clone().unwrap_or_default(),
            }
        })
        .collect();
    let banner = banner.or_else(|| {
        l.unreadable.as_ref().map(|e| {
            Banner::bad(
                "The stored overrides can't be read.",
                format!("{e}. Saving replaces them; the old text stays in History."),
            )
        })
    });
    render(
        status,
        OverridesPage {
            title: "overrides",
            shell: Shell::new(st, authed, "overrides"),
            index: l.index,
            rows,
            banner,
            form,
        },
    )
}

fn failed(st: &AppState, authed: &Authed, f: (StatusCode, Banner)) -> Response {
    let (status, banner) = f;
    page(
        st,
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

#[derive(Deserialize, Default)]
#[serde(default)]
struct ShowQuery {
    edit: Option<usize>,
}

async fn show(State(st): State<Shared>, authed: Authed, Query(q): Query<ShowQuery>) -> Response {
    let l = match load(&st).await {
        Ok(l) => l,
        Err(f) => return failed(&st, &authed, *f),
    };
    let form = q
        .edit
        .and_then(|i| l.overrides.entries.get(i).map(|e| (i, e)))
        .map(|(i, e)| FormView {
            editing: Some(i),
            host: names_text(e),
            ip: e.ip.to_string(),
            note: e.note.clone().unwrap_or_default(),
        })
        .unwrap_or_default();
    page(&st, &authed, StatusCode::OK, &l, None, form)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Form {
    action: String,
    index: u64,
    row: usize,
    host: String,
    ip: String,
    note: String,
    confirm: String,
}

/// One entry from the form fields, checked by the same parser that reads the stored text.
fn entry_from(f: &Form) -> Result<crate::overrides::OverrideEntry, String> {
    let (host, ip) = (f.host.trim(), f.ip.trim());
    if host.is_empty() {
        return Err("Enter a hostname".into());
    }
    if host.contains('#') || ip.contains(char::is_whitespace) {
        return Err("The hostname or address has a character that is not allowed".into());
    }
    let note = f.note.trim().replace(['\r', '\n'], " ");
    let mut line = format!("{ip} {host}");
    if !note.is_empty() {
        line.push_str(&format!(" # {note}"));
    }
    let parsed = Overrides::parse(&line).map_err(|e| {
        let m = e.to_string();
        m.strip_prefix("line 1: ").unwrap_or(&m).to_string()
    })?;
    parsed
        .entries
        .into_iter()
        .next()
        .ok_or_else(|| "Enter a hostname and an address".to_string())
}

async fn save(State(st): State<Shared>, authed: Authed, CsrfForm(f): CsrfForm<Form>) -> Response {
    let l = match load(&st).await {
        Ok(l) => l,
        Err(failed_load) => return failed(&st, &authed, *failed_load),
    };
    let form = FormView {
        editing: (f.action == "edit").then_some(f.row),
        host: f.host.clone(),
        ip: f.ip.clone(),
        note: f.note.clone(),
    };
    if f.index != l.index {
        return conflict(&st, &authed).await;
    }
    let invalid = |msg: String| {
        page(
            &st,
            &authed,
            StatusCode::UNPROCESSABLE_ENTITY,
            &l,
            Some(Banner::bad("Not saved.", msg)),
            form.clone(),
        )
    };
    let mut next = l.overrides.clone();
    let missing = || "That override no longer exists.".to_string();
    match f.action.as_str() {
        "add" => match entry_from(&f) {
            Ok(e) => next.entries.push(e),
            Err(m) => return invalid(m),
        },
        "edit" => match entry_from(&f) {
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
    match st
        .writer
        .save_overrides(&next, l.index, f.confirm == "yes")
        .await
    {
        Ok(SaveOutcome::Saved { .. }) => Redirect::to("/overrides").into_response(),
        Ok(SaveOutcome::Conflict { .. }) => conflict(&st, &authed).await,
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
            page(
                &st,
                &authed,
                StatusCode::OK,
                &l,
                Some(banner),
                FormView::default(),
            )
        }
        Ok(SaveOutcome::Invalid(issues)) => page(
            &st,
            &authed,
            StatusCode::UNPROCESSABLE_ENTITY,
            &l,
            Some(Banner::bad("Not saved.", issue_text(&issues))),
            form,
        ),
        Err(e) => {
            let (status, banner) = write_failure(&e);
            page(&st, &authed, status, &l, Some(banner), form)
        }
    }
}

/// The current list, read again, with the conflict banner.
async fn conflict(st: &AppState, authed: &Authed) -> Response {
    match load(st).await {
        Ok(l) => page(
            st,
            authed,
            StatusCode::CONFLICT,
            &l,
            Some(Banner::conflict("list", "/overrides".into(), "Reload")),
            FormView::default(),
        ),
        Err(f) => failed(st, authed, *f),
    }
}
