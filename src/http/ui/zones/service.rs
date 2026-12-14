use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use hickory_proto::rr::RData;
use hickory_proto::rr::rdata::NS;

use super::forms::{DeleteForm, RecordForm, ShowQuery, SoaForm, ZoneForm};
use super::view::{
    AddZone, Chip, FormView, Row, SoaView, ViewOptions, ZoneCard, ZoneListView, ZoneView,
};
use super::{Loaded, RecordKind, Ttl};
use crate::http::ui::{Authed, Banner, Confirm, NameInput, PageRenderer, Shared, Shell};
use crate::store::SaveOutcome;
use crate::validate::Issue;
use crate::zone::{SoaFields, SoaSerial, Zone, ZoneRecord};

pub struct ZonePageService {
    state: Shared,
}

impl ZonePageService {
    pub fn new(state: Shared) -> ZonePageService {
        ZonePageService { state }
    }

    /// Read the zone from KV. The error is a finished response.
    async fn load(&self, authed: &Authed, label: &str) -> Result<Loaded, Response> {
        let Some((label, name)) = Loaded::zone_name(label) else {
            return Err(self.zones_page(
                authed,
                StatusCode::NOT_FOUND,
                Some(Banner::bad(format!("There is no zone named {label}."), "")),
                AddZone::default(),
            ));
        };
        match self.state.writer.read(&format!("zones/{label}")).await {
            Ok(Some((bytes, index))) => {
                let parsed = std::str::from_utf8(&bytes)
                    .map_err(|e| e.to_string())
                    .and_then(|t| Zone::parse(&name.to_ascii(), t).map_err(|e| e.to_string()));
                match parsed {
                    Ok(zone) => Ok(Loaded {
                        label,
                        name,
                        zone,
                        index,
                    }),
                    Err(e) => Err(self.zones_page(
                        authed,
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Some(Banner::bad(format!("The zone {label} can't be read."), e)),
                        AddZone::default(),
                    )),
                }
            }
            Ok(None) => Err(self.zones_page(
                authed,
                StatusCode::NOT_FOUND,
                Some(Banner::bad(format!("There is no zone named {label}."), "")),
                AddZone::default(),
            )),
            Err(e) => {
                let (status, banner) = Banner::from_write_error(&e);
                Err(self.zones_page(authed, status, Some(banner), AddZone::default()))
            }
        }
    }

    fn zones_page(
        &self,
        authed: &Authed,
        status: StatusCode,
        banner: Option<Banner>,
        add: AddZone,
    ) -> Response {
        let snap = self.state.snapshot.load();
        let zones = snap
            .zones
            .iter()
            .map(|(name, z)| ZoneCard::of(name, z))
            .collect();
        PageRenderer::render(
            status,
            ZoneListView {
                title: "zones",
                shell: Shell::new(&self.state, authed, "zones"),
                zones,
                banner,
                add,
            },
        )
    }

    fn zone_response(
        &self,
        authed: &Authed,
        l: &Loaded,
        status: StatusCode,
        view: ViewOptions,
    ) -> Response {
        let origin = &l.zone.origin;
        let needle = view.q.trim().to_lowercase();
        let mut all: Vec<Row> = l
            .zone
            .records
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let kind = RecordKind::kind_of(&r.data);
                Row {
                    idx: Some(i),
                    cls: format!("badge t-{kind}"),
                    kind,
                    name: Row::relative(&r.name, origin),
                    value: RecordKind::value_of(&r.data),
                    ttl: Ttl::text(r.ttl),
                    note: r.note.clone().unwrap_or_default(),
                }
            })
            .collect();
        all.extend(l.zone.raw.iter().map(|r| Row {
            idx: None,
            cls: "badge t-raw".into(),
            kind: RecordKind::raw_kind(&r.text),
            name: Row::relative(&r.name, origin),
            value: r.text.clone(),
            ttl: String::new(),
            note: String::new(),
        }));
        let total = all.len();
        let kinds: Vec<String> = {
            let mut k: Vec<String> = all.iter().map(|r| r.kind.clone()).collect();
            k.sort();
            k.dedup();
            k
        };
        let rows: Vec<Row> = all
            .into_iter()
            .filter(|r| view.kind.is_empty() || r.kind.eq_ignore_ascii_case(&view.kind))
            .filter(|r| {
                needle.is_empty()
                    || [&r.name, &r.value, &r.note, &r.kind]
                        .iter()
                        .any(|f| f.to_lowercase().contains(&needle))
            })
            .collect();
        let base = format!("/zones/{}", l.label);
        let mut chips = vec![Chip {
            label: "All".into(),
            href: format!("{base}{}", Chip::query_string(&view.q, "")),
            on: view.kind.is_empty(),
        }];
        chips.extend(kinds.into_iter().map(|k| Chip {
            href: format!("{base}{}", Chip::query_string(&view.q, &k)),
            on: k.eq_ignore_ascii_case(&view.kind),
            label: k,
        }));
        let filtered = !needle.is_empty() || !view.kind.is_empty();
        PageRenderer::render(
            status,
            ZoneView {
                title: format!("{} records", l.label),
                shell: Shell::new(&self.state, authed, "zones"),
                zone: l.label.clone(),
                index: l.index,
                total,
                rows,
                q: view.q,
                kind: view.kind,
                filtered,
                chips,
                banner: view.banner,
                form: view.form.unwrap_or_else(|| FormView::new(&l.label, "A")),
                soa: SoaView::of(&l.zone.soa),
            },
        )
    }

    /// The page after a refused save: banner and, when given, the form as the person left it.
    fn refuse(
        &self,
        authed: &Authed,
        l: &Loaded,
        status: StatusCode,
        banner: Banner,
        form: Option<FormView>,
    ) -> Response {
        self.zone_response(
            authed,
            l,
            status,
            ViewOptions {
                banner: Some(banner),
                form,
                ..ViewOptions::default()
            },
        )
    }

    /// The page after another writer got in first: the current zone, with the conflict banner.
    async fn conflict(&self, authed: &Authed, label: &str) -> Response {
        match self.load(authed, label).await {
            Ok(l) => self.refuse(
                authed,
                &l,
                StatusCode::CONFLICT,
                Banner::conflict("zone", format!("/zones/{}", l.label), "Reload zone"),
                None,
            ),
            Err(resp) => resp,
        }
    }

    pub fn list(&self, authed: &Authed) -> Response {
        self.zones_page(authed, StatusCode::OK, None, AddZone::default())
    }

    pub async fn show(&self, authed: &Authed, label: &str, q: ShowQuery) -> Response {
        let l = match self.load(authed, label).await {
            Ok(l) => l,
            Err(resp) => return resp,
        };
        let form = q
            .edit
            .and_then(|i| l.zone.records.get(i).map(|r| (i, r)))
            .map(|(i, r)| {
                FormView::from_form(&l.label, Some(i), &RecordForm::of_record(r, &l.zone.origin))
            });
        self.zone_response(
            authed,
            &l,
            StatusCode::OK,
            ViewOptions {
                form,
                q: q.q,
                kind: q.kind,
                ..ViewOptions::default()
            },
        )
    }

    fn create_failed(
        &self,
        authed: &Authed,
        status: StatusCode,
        msg: String,
        f: &ZoneForm,
    ) -> Response {
        self.zones_page(
            authed,
            status,
            Some(Banner::bad("The zone was not created.", msg)),
            AddZone::of(f),
        )
    }

    pub async fn create(&self, authed: &Authed, f: ZoneForm) -> Response {
        let label = f.name.trim().trim_end_matches('.').to_ascii_lowercase();
        // The syncer skips names it cannot serve, so refuse them here.
        let origin = match Loaded::zone_name(&label) {
            Some((_, n)) if !label.is_empty() => n,
            _ => {
                return self.create_failed(
                    authed,
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!("`{}` is not a valid zone name", f.name.trim()),
                    &f,
                );
            }
        };
        let (mname, rname) = match (
            NameInput::target(&f.mname, &origin),
            NameInput::target(&f.rname, &origin),
        ) {
            (Ok(m), Ok(r)) => (m, r),
            (Err(e), _) | (_, Err(e)) => {
                return self.create_failed(
                    authed,
                    StatusCode::UNPROCESSABLE_ENTITY,
                    e.to_string(),
                    &f,
                );
            }
        };
        let today = self.state.writer.today();
        let new = Zone {
            origin: origin.clone(),
            soa: SoaFields {
                mname: mname.clone(),
                rname,
                // A date-style start: `next` moves any date-style serial to today's `YYYYMMDD00`.
                serial: SoaSerial::next(1_000_000_000, today),
                refresh: 3600,
                retry: 900,
                expire: 1_209_600,
                minimum: 300,
                ttl: 300,
            },
            records: vec![ZoneRecord {
                name: origin.clone(),
                ttl: None,
                data: RData::NS(NS(mname)),
                note: None,
            }],
            raw: vec![],
        };
        match self.state.writer.create_zone(&origin, new).await {
            Ok(SaveOutcome::Saved { .. }) => {
                Redirect::to(&format!("/zones/{label}")).into_response()
            }
            Ok(SaveOutcome::Conflict { .. }) => self.create_failed(
                authed,
                StatusCode::CONFLICT,
                format!("A zone named {label} already exists."),
                &f,
            ),
            Ok(SaveOutcome::Invalid(issues)) => self.create_failed(
                authed,
                StatusCode::UNPROCESSABLE_ENTITY,
                Issue::text_of(&issues),
                &f,
            ),
            Ok(SaveOutcome::NeedsBulkConfirm { .. }) => self.create_failed(
                authed,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Unexpected answer from the writer.".into(),
                &f,
            ),
            Err(e) => {
                let (status, banner) = Banner::from_write_error(&e);
                self.zones_page(authed, status, Some(banner), AddZone::of(&f))
            }
        }
    }

    /// Save `zone` made from `l` by one change. `form` is shown again when the save is refused.
    async fn commit(
        &self,
        authed: &Authed,
        l: Loaded,
        zone: Zone,
        confirm_bulk: bool,
        again: Option<Confirm>,
        form: Option<FormView>,
    ) -> Response {
        let today = self.state.writer.today();
        match self
            .state
            .writer
            .save_zone(&l.name, zone, l.index, confirm_bulk, today)
            .await
        {
            Ok(SaveOutcome::Saved { .. }) => {
                Redirect::to(&format!("/zones/{}", l.label)).into_response()
            }
            Ok(SaveOutcome::Conflict { .. }) => self.conflict(authed, &l.label).await,
            Ok(SaveOutcome::NeedsBulkConfirm { removed, total }) => {
                let Some(again) = again else {
                    return self.refuse(
                        authed,
                        &l,
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Banner::bad("Not saved.", "Unexpected answer from the writer."),
                        form,
                    );
                };
                self.refuse(
                    authed,
                    &l,
                    StatusCode::OK,
                    Banner::confirm(
                        format!("This removes {removed} of {total} records."),
                        "That is more than half of the zone. Confirm to save it anyway.".into(),
                        again,
                    ),
                    form,
                )
            }
            Ok(SaveOutcome::Invalid(issues)) => self.refuse(
                authed,
                &l,
                StatusCode::UNPROCESSABLE_ENTITY,
                Banner::bad("Not saved.", Issue::text_of(&issues)),
                form,
            ),
            Err(e) => {
                let (status, banner) = Banner::from_write_error(&e);
                self.refuse(authed, &l, status, banner, form)
            }
        }
    }

    pub async fn add_record(&self, authed: &Authed, label: &str, f: RecordForm) -> Response {
        self.save_record(authed, label, None, f).await
    }

    pub async fn edit_record(
        &self,
        authed: &Authed,
        label: &str,
        idx: usize,
        f: RecordForm,
    ) -> Response {
        self.save_record(authed, label, Some(idx), f).await
    }

    async fn save_record(
        &self,
        authed: &Authed,
        label: &str,
        idx: Option<usize>,
        f: RecordForm,
    ) -> Response {
        let l = match self.load(authed, label).await {
            Ok(l) => l,
            Err(resp) => return resp,
        };
        if f.index != l.index {
            return self.conflict(authed, &l.label).await;
        }
        let form = FormView::from_form(&l.label, idx, &f);
        let invalid = |msg: String| {
            self.refuse(
                authed,
                &l,
                StatusCode::UNPROCESSABLE_ENTITY,
                Banner::bad("Not saved.", msg),
                Some(form.clone()),
            )
        };
        let rec = match f.build_record(&l.zone.origin) {
            Ok(r) => r,
            Err(msg) => return invalid(msg),
        };
        let mut zone = l.zone.clone();
        match idx {
            Some(i) => match zone.records.get_mut(i) {
                Some(slot) => *slot = rec,
                None => return invalid("That record no longer exists.".into()),
            },
            None => zone.records.push(rec),
        }
        self.commit(authed, l, zone, false, None, Some(form)).await
    }

    pub async fn delete_record(
        &self,
        authed: &Authed,
        label: &str,
        idx: usize,
        f: DeleteForm,
    ) -> Response {
        let l = match self.load(authed, label).await {
            Ok(l) => l,
            Err(resp) => return resp,
        };
        if f.index != l.index {
            return self.conflict(authed, &l.label).await;
        }
        let mut zone = l.zone.clone();
        if idx >= zone.records.len() {
            return self.refuse(
                authed,
                &l,
                StatusCode::UNPROCESSABLE_ENTITY,
                Banner::bad("Not deleted.", "That record no longer exists."),
                None,
            );
        }
        zone.records.remove(idx);
        let again = Confirm {
            action: format!("/zones/{}/records/{idx}/delete", l.label),
            label: "Delete anyway",
            fields: vec![
                ("index".into(), l.index.to_string()),
                ("confirm_bulk".into(), "1".into()),
            ],
        };
        let bulk = !f.confirm_bulk.is_empty();
        self.commit(authed, l, zone, bulk, Some(again), None).await
    }

    pub async fn delete_zone(&self, authed: &Authed, label: &str, f: DeleteForm) -> Response {
        let l = match self.load(authed, label).await {
            Ok(l) => l,
            Err(resp) => return resp,
        };
        if f.index != l.index {
            return self.conflict(authed, &l.label).await;
        }
        if f.confirm != "yes" {
            let banner = Banner::confirm(
                format!("Delete {}?", l.label),
                format!(
                    "This removes the zone and its {} records from both nodes. A copy stays in History.",
                    l.zone.record_count()
                ),
                Confirm {
                    action: format!("/zones/{}/delete", l.label),
                    label: "Delete zone",
                    fields: vec![
                        ("index".into(), l.index.to_string()),
                        ("confirm".into(), "yes".into()),
                    ],
                },
            );
            return self.refuse(authed, &l, StatusCode::OK, banner, None);
        }
        match self.state.writer.delete_zone(&l.name, l.index).await {
            Ok(SaveOutcome::Saved { .. }) => Redirect::to("/zones").into_response(),
            Ok(SaveOutcome::Conflict { .. }) => self.conflict(authed, &l.label).await,
            Ok(_) => self.refuse(
                authed,
                &l,
                StatusCode::INTERNAL_SERVER_ERROR,
                Banner::bad("Not deleted.", "Unexpected answer from the writer."),
                None,
            ),
            Err(e) => {
                let (status, banner) = Banner::from_write_error(&e);
                self.refuse(authed, &l, status, banner, None)
            }
        }
    }

    pub async fn save_soa(&self, authed: &Authed, label: &str, f: SoaForm) -> Response {
        let l = match self.load(authed, label).await {
            Ok(l) => l,
            Err(resp) => return resp,
        };
        if f.index != l.index {
            return self.conflict(authed, &l.label).await;
        }
        match f.parse(&l.zone.origin, l.zone.soa.serial) {
            Ok(soa) => {
                let mut zone = l.zone.clone();
                zone.soa = soa;
                self.commit(authed, l, zone, false, None, None).await
            }
            Err(msg) => self.refuse(
                authed,
                &l,
                StatusCode::UNPROCESSABLE_ENTITY,
                Banner::bad("Not saved.", msg),
                None,
            ),
        }
    }
}
