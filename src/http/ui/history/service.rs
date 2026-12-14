use std::collections::BTreeSet;
use std::time::{Duration, UNIX_EPOCH};

use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};

use super::forms::{IndexQuery, RestoreForm, ShowQuery};
use super::view::{HistoryView, Item, Version};
use super::{ItemKey, LineDiff, VersionTime};
use crate::http::ui::{Authed, Banner, PageRenderer, Shared, Shell};
use crate::store::{HistoryEntry, SaveOutcome};
use crate::validate::Issue;
use crate::zone::Zone;

pub struct HistoryPageService {
    state: Shared,
}

impl HistoryPageService {
    pub fn new(state: Shared) -> HistoryPageService {
        HistoryPageService { state }
    }

    /// Every item that has a live value, a snapshot zone or a history entry.
    async fn items(&self, selected: &str) -> Result<Vec<Item>, Box<Banner>> {
        let mut keys: BTreeSet<String> = ["overrides".to_string(), "shared.hcl".to_string()].into();
        for name in self.state.snapshot.load().zones.keys() {
            keys.insert(format!("zones/{}", name.to_ascii().trim_end_matches('.')));
        }
        match self.state.writer.list("history/").await {
            Ok(list) => {
                for (k, _) in list {
                    let key = k
                        .strip_prefix("history/")
                        .and_then(|r| r.rsplit_once('/'))
                        .map(|(key, _)| key.to_string());
                    keys.extend(key);
                }
            }
            Err(e) => return Err(Box::new(Banner::from_write_error(&e).1)),
        }
        keys.retain(|k| ItemKey::is_valid(k));
        Ok(keys
            .into_iter()
            .map(|key| Item {
                on: key == selected,
                key,
            })
            .collect())
    }

    fn empty_page(
        &self,
        authed: &Authed,
        key: &str,
        items: Vec<Item>,
        banner: Option<Banner>,
    ) -> HistoryView {
        HistoryView::empty(
            Shell::new(&self.state, authed, "history"),
            key,
            items,
            banner,
        )
    }

    fn unknown(&self, authed: &Authed, key: &str) -> Response {
        let banner = Banner::bad(format!("There is no history for {key}."), "");
        PageRenderer::render(
            StatusCode::NOT_FOUND,
            self.empty_page(authed, "", Vec::new(), Some(banner)),
        )
    }

    pub async fn index(&self, authed: &Authed, q: IndexQuery) -> Response {
        if ItemKey::is_valid(&q.item) {
            return Redirect::to(&format!("/history/{}", ItemKey::encode(&q.item))).into_response();
        }
        match self.items("").await {
            Ok(items) => {
                PageRenderer::render(StatusCode::OK, self.empty_page(authed, "", items, None))
            }
            Err(b) => PageRenderer::render(
                StatusCode::SERVICE_UNAVAILABLE,
                self.empty_page(authed, "", Vec::new(), Some(*b)),
            ),
        }
    }

    pub async fn show(&self, authed: &Authed, key: &str, q: ShowQuery) -> Response {
        self.view(authed, key, q.at, StatusCode::OK, None).await
    }

    async fn view(
        &self,
        authed: &Authed,
        key: &str,
        at: Option<u64>,
        status: StatusCode,
        banner: Option<Banner>,
    ) -> Response {
        if !ItemKey::is_valid(key) {
            return self.unknown(authed, key);
        }
        let (live, entries) = match (
            self.state.writer.read(key).await,
            self.state.writer.history(key).await,
        ) {
            (Ok(l), Ok(h)) => (l, h),
            (Err(e), _) | (_, Err(e)) => {
                let (status, b) = Banner::from_write_error(&e);
                return PageRenderer::render(
                    status,
                    self.empty_page(authed, key, Vec::new(), Some(b)),
                );
            }
        };
        let items = match self.items(key).await {
            Ok(i) => i,
            Err(b) => {
                return PageRenderer::render(
                    StatusCode::SERVICE_UNAVAILABLE,
                    self.empty_page(authed, key, Vec::new(), Some(*b)),
                );
            }
        };
        let live_index = live.as_ref().map_or(0, |(_, i)| *i);
        let live_text = live
            .as_ref()
            .map(|(v, _)| String::from_utf8_lossy(v).into_owned())
            .unwrap_or_default();
        let chosen: Option<&HistoryEntry> = match at {
            Some(ms) => entries.iter().find(|e| VersionTime::millis(e.at) == ms),
            None => entries.first(),
        };
        let base = format!("/history/{}", ItemKey::encode(key));
        let versions = entries
            .iter()
            .map(|e| {
                let text = String::from_utf8_lossy(&e.value);
                let serial = key
                    .strip_prefix("zones/")
                    .and_then(|z| Zone::parse(&format!("{z}."), &text).ok())
                    .map(|z| z.soa.serial.to_string())
                    .unwrap_or_default();
                Version {
                    href: format!("{base}?at={}", VersionTime::millis(e.at)),
                    when: VersionTime::text(e.at),
                    serial,
                    summary: format!("{} lines", text.lines().count()),
                    on: chosen.is_some_and(|c| c.at == e.at),
                }
            })
            .collect();
        let mut p = self.empty_page(authed, key, items, banner);
        p.versions = versions;
        if let Some(c) = chosen {
            let diff = LineDiff::between(&live_text, &String::from_utf8_lossy(&c.value));
            let added = diff.iter().filter(|d| d.cls == "add").count();
            let removed = diff.iter().filter(|d| d.cls == "del").count();
            p.heading = format!("{} compared with now", VersionTime::text(c.at));
            p.effect = format!(
                "Restoring puts back {added} {} and removes {removed}.",
                if added == 1 { "line" } else { "lines" }
            );
            p.at = VersionTime::millis(c.at).to_string();
            p.live_index = live_index;
            p.diff = diff;
        }
        PageRenderer::render(status, p)
    }

    pub async fn restore(&self, authed: &Authed, key: &str, f: RestoreForm) -> Response {
        if !ItemKey::is_valid(key) {
            return self.unknown(authed, key);
        }
        let at = UNIX_EPOCH + Duration::from_millis(f.at);
        // The index the diff page was rendered from: a newer live value is a conflict.
        let expected = f.index;
        let refuse =
            |status: StatusCode, b: Banner| self.view(authed, key, Some(f.at), status, Some(b));
        match self.state.writer.restore(key, at, expected).await {
            Ok(SaveOutcome::Saved { .. }) => {
                Redirect::to(&format!("/history/{}", ItemKey::encode(key))).into_response()
            }
            Ok(SaveOutcome::Conflict { .. }) => {
                refuse(
                    StatusCode::CONFLICT,
                    Banner::conflict(
                        "item",
                        format!("/history/{}", ItemKey::encode(key)),
                        "Reload",
                    ),
                )
                .await
            }
            Ok(SaveOutcome::Invalid(issues)) => {
                refuse(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Banner::bad("Not restored.", Issue::text_of(&issues)),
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
            Err(crate::errors::WriteError::Bad(m)) => {
                refuse(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Banner::bad("Not restored.", m),
                )
                .await
            }
            Err(e) => {
                let (status, b) = Banner::from_write_error(&e);
                refuse(status, b).await
            }
        }
    }
}
