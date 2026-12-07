//! History: the earlier versions of each item, a line diff against the live one, and restore.
//! A restore is a normal save with the live key's ModifyIndex, so it gets its own history entry.

use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use askama::Template;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use chrono::NaiveDate;
use serde::Deserialize;

use super::auth::{Authed, CsrfForm};
use super::common::{Banner, issue_text, render, write_failure};
use super::{AppState, Shared, Shell};
use crate::store::apply::valid_zone_name;
use crate::store::write::{HistoryEntry, SaveOutcome};
use crate::zone;

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/history", get(index))
        .route("/history/{key}", get(show))
        .route("/history/{key}/restore", post(restore))
}

/// A key this page can show: the overrides, the shared settings or a zone.
fn valid_key(key: &str) -> bool {
    key == "overrides"
        || key == "shared.hcl"
        || key
            .strip_prefix("zones/")
            .is_some_and(|z| !z.ends_with('.') && valid_zone_name(z))
}

fn enc(key: &str) -> String {
    key.replace('/', "%2F")
}

struct Item {
    key: String,
    on: bool,
}

struct Version {
    href: String,
    when: String,
    serial: String,
    summary: String,
    on: bool,
}

struct DiffLine {
    cls: &'static str,
    sign: &'static str,
    text: String,
}

#[derive(Template)]
#[template(path = "history.html")]
struct HistoryPage {
    title: &'static str,
    shell: Shell,
    key: String,
    enc: String,
    items: Vec<Item>,
    versions: Vec<Version>,
    diff: Vec<DiffLine>,
    heading: String,
    effect: String,
    at: String,
    live_index: u64,
    banner: Option<Banner>,
}

/// `2026-12-06 13:41:07 UTC`
fn when_text(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = i32::try_from(secs / 86_400).unwrap_or(0);
    let date = NaiveDate::from_num_days_from_ce_opt(719_163 + days).unwrap_or_default();
    let rest = secs % 86_400;
    format!(
        "{date} {:02}:{:02}:{:02} UTC",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

fn ms_of(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Lines from `current` to `old`: `-` is on the live version only, `+` is on the old one only.
/// Restoring `old` removes the first and brings back the second.
fn line_diff(current: &str, old: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = current.lines().collect();
    let b: Vec<&str> = old.lines().collect();
    let line = |sign, cls, t: &str| DiffLine {
        cls,
        sign,
        text: t.to_string(),
    };
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let post = a[pre..]
        .iter()
        .rev()
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&a[pre..a.len() - post], &b[pre..b.len() - post]);
    let mut out: Vec<DiffLine> = a[..pre].iter().map(|t| line(" ", "", t)).collect();
    if ma.len().saturating_mul(mb.len()) > 4_000_000 {
        // Too large for the table: show it as one removal and one addition.
        out.extend(ma.iter().map(|t| line("\u{2212}", "del", t)));
        out.extend(mb.iter().map(|t| line("+", "add", t)));
    } else {
        // Longest common subsequence of the differing middle.
        let w = mb.len() + 1;
        let mut t = vec![0u32; (ma.len() + 1) * w];
        for i in (0..ma.len()).rev() {
            for j in (0..mb.len()).rev() {
                t[i * w + j] = if ma[i] == mb[j] {
                    t[(i + 1) * w + j + 1] + 1
                } else {
                    t[(i + 1) * w + j].max(t[i * w + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < ma.len() || j < mb.len() {
            if i < ma.len() && j < mb.len() && ma[i] == mb[j] {
                out.push(line(" ", "", ma[i]));
                i += 1;
                j += 1;
            } else if j < mb.len() && (i == ma.len() || t[i * w + j + 1] >= t[(i + 1) * w + j]) {
                out.push(line("+", "add", mb[j]));
                j += 1;
            } else {
                out.push(line("\u{2212}", "del", ma[i]));
                i += 1;
            }
        }
    }
    out.extend(a[a.len() - post..].iter().map(|t| line(" ", "", t)));
    out
}

/// Every item that has a live value, a snapshot zone or a history entry.
async fn items(st: &AppState, selected: &str) -> Result<Vec<Item>, Box<Banner>> {
    let mut keys: BTreeSet<String> = ["overrides".to_string(), "shared.hcl".to_string()].into();
    for name in st.snapshot.load().zones.keys() {
        keys.insert(format!("zones/{}", name.to_ascii().trim_end_matches('.')));
    }
    match st.writer.list("history/").await {
        Ok(list) => {
            for (k, _) in list {
                let key = k
                    .strip_prefix("history/")
                    .and_then(|r| r.rsplit_once('/'))
                    .map(|(key, _)| key.to_string());
                keys.extend(key);
            }
        }
        Err(e) => return Err(Box::new(write_failure(&e).1)),
    }
    keys.retain(|k| valid_key(k));
    Ok(keys
        .into_iter()
        .map(|key| Item {
            on: key == selected,
            key,
        })
        .collect())
}

fn empty_page(
    st: &AppState,
    authed: &Authed,
    key: &str,
    items: Vec<Item>,
    banner: Option<Banner>,
) -> HistoryPage {
    HistoryPage {
        title: "history",
        shell: Shell::new(st, authed, "history"),
        key: key.to_string(),
        enc: enc(key),
        items,
        versions: Vec::new(),
        diff: Vec::new(),
        heading: String::new(),
        effect: String::new(),
        at: String::new(),
        live_index: 0,
        banner,
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct IndexQuery {
    item: String,
}

async fn index(State(st): State<Shared>, authed: Authed, Query(q): Query<IndexQuery>) -> Response {
    if valid_key(&q.item) {
        return Redirect::to(&format!("/history/{}", enc(&q.item))).into_response();
    }
    match items(&st, "").await {
        Ok(items) => render(StatusCode::OK, empty_page(&st, &authed, "", items, None)),
        Err(b) => render(
            StatusCode::SERVICE_UNAVAILABLE,
            empty_page(&st, &authed, "", Vec::new(), Some(*b)),
        ),
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ShowQuery {
    at: Option<u64>,
}

fn unknown(st: &AppState, authed: &Authed, key: &str) -> Response {
    let banner = Banner::bad(format!("There is no history for {key}."), "");
    render(
        StatusCode::NOT_FOUND,
        empty_page(st, authed, "", Vec::new(), Some(banner)),
    )
}

async fn show(
    State(st): State<Shared>,
    authed: Authed,
    Path(key): Path<String>,
    Query(q): Query<ShowQuery>,
) -> Response {
    view(&st, &authed, &key, q.at, StatusCode::OK, None).await
}

async fn view(
    st: &AppState,
    authed: &Authed,
    key: &str,
    at: Option<u64>,
    status: StatusCode,
    banner: Option<Banner>,
) -> Response {
    if !valid_key(key) {
        return unknown(st, authed, key);
    }
    let (live, entries) = match (st.writer.read(key).await, st.writer.history(key).await) {
        (Ok(l), Ok(h)) => (l, h),
        (Err(e), _) | (_, Err(e)) => {
            let (status, b) = write_failure(&e);
            return render(status, empty_page(st, authed, key, Vec::new(), Some(b)));
        }
    };
    let items = match items(st, key).await {
        Ok(i) => i,
        Err(b) => {
            return render(
                StatusCode::SERVICE_UNAVAILABLE,
                empty_page(st, authed, key, Vec::new(), Some(*b)),
            );
        }
    };
    let live_index = live.as_ref().map_or(0, |(_, i)| *i);
    let live_text = live
        .as_ref()
        .map(|(v, _)| String::from_utf8_lossy(v).into_owned())
        .unwrap_or_default();
    let chosen: Option<&HistoryEntry> = match at {
        Some(ms) => entries.iter().find(|e| ms_of(e.at) == ms),
        None => entries.first(),
    };
    let base = format!("/history/{}", enc(key));
    let versions = entries
        .iter()
        .map(|e| {
            let text = String::from_utf8_lossy(&e.value);
            let serial = key
                .strip_prefix("zones/")
                .and_then(|z| zone::parse(&format!("{z}."), &text).ok())
                .map(|z| z.soa.serial.to_string())
                .unwrap_or_default();
            Version {
                href: format!("{base}?at={}", ms_of(e.at)),
                when: when_text(e.at),
                serial,
                summary: format!("{} lines", text.lines().count()),
                on: chosen.is_some_and(|c| c.at == e.at),
            }
        })
        .collect();
    let mut p = empty_page(st, authed, key, items, banner);
    p.versions = versions;
    if let Some(c) = chosen {
        let diff = line_diff(&live_text, &String::from_utf8_lossy(&c.value));
        let added = diff.iter().filter(|d| d.cls == "add").count();
        let removed = diff.iter().filter(|d| d.cls == "del").count();
        p.heading = format!("{} compared with now", when_text(c.at));
        p.effect = format!(
            "Restoring puts back {added} {} and removes {removed}.",
            if added == 1 { "line" } else { "lines" }
        );
        p.at = ms_of(c.at).to_string();
        p.live_index = live_index;
        p.diff = diff;
    }
    render(status, p)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RestoreForm {
    at: u64,
    /// ModifyIndex of the live key when the diff page was rendered.
    index: u64,
}

async fn restore(
    State(st): State<Shared>,
    authed: Authed,
    Path(key): Path<String>,
    CsrfForm(f): CsrfForm<RestoreForm>,
) -> Response {
    if !valid_key(&key) {
        return unknown(&st, &authed, &key);
    }
    let at = UNIX_EPOCH + Duration::from_millis(f.at);
    // The index the diff page was rendered from: a newer live value is a conflict.
    let expected = f.index;
    let refuse =
        |status: StatusCode, b: Banner| view(&st, &authed, &key, Some(f.at), status, Some(b));
    match st.writer.restore(&key, at, expected).await {
        Ok(SaveOutcome::Saved { .. }) => {
            Redirect::to(&format!("/history/{}", enc(&key))).into_response()
        }
        Ok(SaveOutcome::Conflict { .. }) => {
            refuse(
                StatusCode::CONFLICT,
                Banner::conflict("item", format!("/history/{}", enc(&key)), "Reload"),
            )
            .await
        }
        Ok(SaveOutcome::Invalid(issues)) => {
            refuse(
                StatusCode::UNPROCESSABLE_ENTITY,
                Banner::bad("Not restored.", issue_text(&issues)),
            )
            .await
        }
        Ok(SaveOutcome::NeedsBulkConfirm { .. }) => {
            refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                Banner::bad("Not restored.", "Unexpected answer from the writer."),
            )
            .await
        }
        Err(crate::store::write::WriteError::Bad(m)) => {
            refuse(
                StatusCode::UNPROCESSABLE_ENTITY,
                Banner::bad("Not restored.", m),
            )
            .await
        }
        Err(e) => {
            let (status, b) = write_failure(&e);
            refuse(status, b).await
        }
    }
}
