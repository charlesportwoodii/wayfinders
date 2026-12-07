//! Zones list and zone page: add, edit and delete records, edit the SOA, create and delete
//! zones. Every form carries the KV ModifyIndex it was rendered from; the writer refuses a save
//! made from an older one, so nothing is overwritten without notice.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, Ipv6Addr};

use askama::Template;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use hickory_proto::rr::rdata::{A, AAAA, CNAME, MX, NS, SRV, TXT};
use hickory_proto::rr::{Name, RData};
use serde::Deserialize;

use super::auth::{Authed, CsrfForm};
use super::common::{Banner, Confirm, issue_text, render, write_failure};
use super::names::{self, NameError};
use super::{AppState, Shared, Shell};
use crate::store::apply::valid_zone_name;
use crate::store::write::SaveOutcome;
use crate::zone::parse::raw_type;
use crate::zone::{self, SoaFields, Zone, ZoneRecord};

const TYPES: [&str; 7] = ["A", "AAAA", "CNAME", "TXT", "MX", "SRV", "NS"];

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/zones", get(list).post(create))
        .route("/zones/{zone}", get(show))
        .route("/zones/{zone}/delete", post(delete_zone))
        .route("/zones/{zone}/records", post(add_record))
        .route("/zones/{zone}/records/{idx}", post(edit_record))
        .route("/zones/{zone}/records/{idx}/delete", post(delete_record))
        .route("/zones/{zone}/soa", post(save_soa))
}

// ---- view types ----

struct Row {
    idx: Option<usize>,
    cls: String,
    kind: String,
    name: String,
    value: String,
    ttl: String,
    note: String,
}

struct Chip {
    label: String,
    href: String,
    on: bool,
}

#[derive(Clone)]
struct FormView {
    title: &'static str,
    action: String,
    submit: &'static str,
    editing: bool,
    name: String,
    value: String,
    ttl: String,
    note: String,
    types: Vec<(&'static str, bool)>,
}

impl FormView {
    fn new(zone: &str, kind: &str) -> FormView {
        FormView {
            title: "New record",
            action: format!("/zones/{zone}/records"),
            submit: "Save record",
            editing: false,
            name: String::new(),
            value: String::new(),
            ttl: String::new(),
            note: String::new(),
            types: TYPES.iter().map(|t| (*t, *t == kind)).collect(),
        }
    }

    fn from_form(zone: &str, edit: Option<usize>, f: &RecordForm) -> FormView {
        let mut v = FormView::new(zone, f.kind.trim());
        if let Some(i) = edit {
            v.title = "Edit record";
            v.action = format!("/zones/{zone}/records/{i}");
            v.submit = "Save changes";
            v.editing = true;
        }
        v.name = f.name.clone();
        v.value = f.value.clone();
        v.ttl = f.ttl.clone();
        v.note = f.note.clone();
        v
    }
}

struct SoaView {
    mname: String,
    rname: String,
    serial: u32,
    refresh: String,
    retry: String,
    expire: String,
    minimum: String,
    ttl: String,
}

impl SoaView {
    fn of(s: &SoaFields) -> SoaView {
        SoaView {
            mname: s.mname.to_string(),
            rname: s.rname.to_string(),
            serial: s.serial,
            refresh: s.refresh.to_string(),
            retry: s.retry.to_string(),
            expire: s.expire.to_string(),
            minimum: s.minimum.to_string(),
            ttl: s.ttl.to_string(),
        }
    }
}

#[derive(Template)]
#[template(path = "zone.html")]
struct ZonePage {
    title: String,
    shell: Shell,
    zone: String,
    index: u64,
    total: usize,
    rows: Vec<Row>,
    q: String,
    kind: String,
    filtered: bool,
    chips: Vec<Chip>,
    banner: Option<Banner>,
    form: FormView,
    soa: SoaView,
}

struct ZoneCard {
    name: String,
    count: usize,
    serial: u32,
    mix: String,
}

#[derive(Default)]
struct AddZone {
    name: String,
    mname: String,
    rname: String,
}

#[derive(Template)]
#[template(path = "zones.html")]
struct ZonesPage {
    title: &'static str,
    shell: Shell,
    zones: Vec<ZoneCard>,
    banner: Option<Banner>,
    add: AddZone,
}

// ---- small helpers ----

/// The name as shown in the table: `@` for the origin, else relative to it.
fn relative(name: &Name, origin: &Name) -> String {
    if name == origin {
        return "@".into();
    }
    let n = name.to_ascii();
    let o = origin.to_ascii();
    n.strip_suffix(&format!(".{o}")).unwrap_or(&n).to_string()
}

fn kind_of(data: &RData) -> String {
    data.record_type().to_string()
}

fn value_of(data: &RData) -> String {
    match data {
        RData::TXT(t) => t
            .txt_data
            .iter()
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect(),
        d => d.to_string(),
    }
}

fn ttl_text(ttl: Option<u32>) -> String {
    let plural = |n: u32, unit: &str| {
        if n == 1 {
            format!("1 {unit}")
        } else {
            format!("{n} {unit}s")
        }
    };
    match ttl {
        None => "default".into(),
        Some(n) if n > 0 && n % 86_400 == 0 => plural(n / 86_400, "day"),
        Some(n) if n > 0 && n % 3_600 == 0 => plural(n / 3_600, "hour"),
        Some(n) if n > 0 && n % 60 == 0 => format!("{} min", n / 60),
        Some(n) => format!("{n} s"),
    }
}

/// Empty is the zone default. Else seconds, or a number with `s`, `m`, `h` or `d`.
fn parse_ttl(s: &str) -> Result<Option<u32>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let bad = || "TTL must be seconds, like 300, or a number with m, h or d, like 5m".to_string();
    let (digits, mult) = match s.chars().last() {
        Some('s') => (&s[..s.len() - 1], 1u32),
        Some('m') => (&s[..s.len() - 1], 60),
        Some('h') => (&s[..s.len() - 1], 3_600),
        Some('d') => (&s[..s.len() - 1], 86_400),
        _ => (s, 1),
    };
    let n: u32 = digits.trim().parse().map_err(|_| bad())?;
    let secs = n
        .checked_mul(mult)
        .filter(|v| *v <= i32::MAX as u32)
        .ok_or_else(bad)?;
    Ok(Some(secs))
}

fn parse_secs(label: &str, s: &str) -> Result<u32, String> {
    s.trim()
        .parse::<u32>()
        .map_err(|_| format!("{label} must be a whole number of seconds"))
}

fn name_err(e: NameError) -> String {
    e.to_string()
}

fn parse_value(kind: &str, v: &str, origin: &Name) -> Result<RData, String> {
    let v = v.trim();
    let target = |s: &str| names::record_target(s, origin).map_err(name_err);
    match kind {
        "A" => v
            .parse::<Ipv4Addr>()
            .map(|a| RData::A(A(a)))
            .map_err(|_| format!("`{v}` is not an IPv4 address")),
        "AAAA" => v
            .parse::<Ipv6Addr>()
            .map(|a| RData::AAAA(AAAA(a)))
            .map_err(|_| format!("`{v}` is not an IPv6 address")),
        "CNAME" => Ok(RData::CNAME(CNAME(target(v)?))),
        "NS" => Ok(RData::NS(NS(target(v)?))),
        "TXT" => {
            if v.is_empty() {
                return Err("The text is empty".into());
            }
            TXT::try_new(v.as_bytes().chunks(255))
                .map(RData::TXT)
                .map_err(|_| "The text is too long for one TXT record".to_string())
        }
        "MX" => {
            let p: Vec<&str> = v.split_whitespace().collect();
            let [pref, host] = p[..] else {
                return Err("MX needs a priority and a name, like `10 mail`".into());
            };
            let pref = pref
                .parse::<u16>()
                .map_err(|_| format!("`{pref}` is not a priority from 0 to 65535"))?;
            Ok(RData::MX(MX::new(pref, target(host)?)))
        }
        "SRV" => {
            let p: Vec<&str> = v.split_whitespace().collect();
            let [prio, weight, port, host] = p[..] else {
                return Err(
                    "SRV needs priority, weight, port and a name, like `10 5 5060 sip`".into(),
                );
            };
            let num = |label: &str, s: &str| {
                s.parse::<u16>()
                    .map_err(|_| format!("{label} `{s}` must be a number from 0 to 65535"))
            };
            Ok(RData::SRV(SRV::new(
                num("Priority", prio)?,
                num("Weight", weight)?,
                num("Port", port)?,
                target(host)?,
            )))
        }
        other => Err(format!("`{other}` is not a record type you can add here")),
    }
}

fn build_record(f: &RecordForm, origin: &Name) -> Result<ZoneRecord, String> {
    let name = names::normalize(&f.name, origin).map_err(name_err)?;
    let ttl = parse_ttl(&f.ttl)?;
    let data = parse_value(f.kind.trim(), &f.value, origin)?;
    let note = Some(f.note.trim())
        .filter(|n| !n.is_empty())
        .map(str::to_string);
    Ok(ZoneRecord {
        name,
        ttl,
        data,
        note,
    })
}

fn query_string(q: &str, kind: &str) -> String {
    let pairs: Vec<(&str, &str)> = [("q", q), ("type", kind)]
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .collect();
    if pairs.is_empty() {
        String::new()
    } else {
        format!(
            "?{}",
            serde_urlencoded::to_string(pairs).unwrap_or_default()
        )
    }
}

// ---- loading ----

struct Loaded {
    label: String,
    name: Name,
    zone: Zone,
    index: u64,
}

fn zone_name(label: &str) -> Option<(String, Name)> {
    if !valid_zone_name(label) {
        return None;
    }
    let label = label.trim_end_matches('.').to_ascii_lowercase();
    let mut name = Name::from_ascii(&label).ok()?;
    name.set_fqdn(true);
    Some((label, name))
}

/// Read the zone from KV. The error is a finished response.
async fn load(st: &AppState, authed: &Authed, label: &str) -> Result<Loaded, Response> {
    let Some((label, name)) = zone_name(label) else {
        return Err(zones_page(
            st,
            authed,
            StatusCode::NOT_FOUND,
            Some(Banner::bad(format!("There is no zone named {label}."), "")),
            AddZone::default(),
        ));
    };
    match st.writer.read(&format!("zones/{label}")).await {
        Ok(Some((bytes, index))) => {
            let parsed = std::str::from_utf8(&bytes)
                .map_err(|e| e.to_string())
                .and_then(|t| zone::parse(&name.to_ascii(), t).map_err(|e| e.to_string()));
            match parsed {
                Ok(zone) => Ok(Loaded {
                    label,
                    name,
                    zone,
                    index,
                }),
                Err(e) => Err(zones_page(
                    st,
                    authed,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Some(Banner::bad(format!("The zone {label} can't be read."), e)),
                    AddZone::default(),
                )),
            }
        }
        Ok(None) => Err(zones_page(
            st,
            authed,
            StatusCode::NOT_FOUND,
            Some(Banner::bad(format!("There is no zone named {label}."), "")),
            AddZone::default(),
        )),
        Err(e) => {
            let (status, banner) = write_failure(&e);
            Err(zones_page(
                st,
                authed,
                status,
                Some(banner),
                AddZone::default(),
            ))
        }
    }
}

// ---- pages ----

fn zones_page(
    st: &AppState,
    authed: &Authed,
    status: StatusCode,
    banner: Option<Banner>,
    add: AddZone,
) -> Response {
    let snap = st.snapshot.load();
    let zones = snap
        .zones
        .iter()
        .map(|(name, z)| {
            let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
            for r in &z.records {
                *kinds.entry(kind_of(&r.data)).or_default() += 1;
            }
            for r in &z.raw {
                *kinds.entry(raw_kind(&r.text)).or_default() += 1;
            }
            ZoneCard {
                name: name.to_ascii().trim_end_matches('.').to_string(),
                count: z.record_count(),
                serial: z.soa.serial,
                mix: kinds
                    .iter()
                    .map(|(k, n)| format!("{n} {k}"))
                    .collect::<Vec<_>>()
                    .join(", "),
            }
        })
        .collect();
    render(
        status,
        ZonesPage {
            title: "zones",
            shell: Shell::new(st, authed, "zones"),
            zones,
            banner,
            add,
        },
    )
}

fn raw_kind(text: &str) -> String {
    let t = raw_type(text).to_string();
    if t.starts_with("Unknown") {
        "RAW".into()
    } else {
        t
    }
}

#[derive(Default)]
struct View {
    banner: Option<Banner>,
    form: Option<FormView>,
    q: String,
    kind: String,
}

fn zone_response(
    st: &AppState,
    authed: &Authed,
    l: &Loaded,
    status: StatusCode,
    view: View,
) -> Response {
    let origin = &l.zone.origin;
    let needle = view.q.trim().to_lowercase();
    let mut all: Vec<Row> = l
        .zone
        .records
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let kind = kind_of(&r.data);
            Row {
                idx: Some(i),
                cls: format!("badge t-{kind}"),
                kind,
                name: relative(&r.name, origin),
                value: value_of(&r.data),
                ttl: ttl_text(r.ttl),
                note: r.note.clone().unwrap_or_default(),
            }
        })
        .collect();
    all.extend(l.zone.raw.iter().map(|r| Row {
        idx: None,
        cls: "badge t-raw".into(),
        kind: raw_kind(&r.text),
        name: relative(&r.name, origin),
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
        href: format!("{base}{}", query_string(&view.q, "")),
        on: view.kind.is_empty(),
    }];
    chips.extend(kinds.into_iter().map(|k| Chip {
        href: format!("{base}{}", query_string(&view.q, &k)),
        on: k.eq_ignore_ascii_case(&view.kind),
        label: k,
    }));
    let filtered = !needle.is_empty() || !view.kind.is_empty();
    render(
        status,
        ZonePage {
            title: format!("{} records", l.label),
            shell: Shell::new(st, authed, "zones"),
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
    st: &AppState,
    authed: &Authed,
    l: &Loaded,
    status: StatusCode,
    banner: Banner,
    form: Option<FormView>,
) -> Response {
    zone_response(
        st,
        authed,
        l,
        status,
        View {
            banner: Some(banner),
            form,
            ..View::default()
        },
    )
}

/// The page after another writer got in first: the current zone, with the conflict banner.
async fn conflict(st: &AppState, authed: &Authed, label: &str) -> Response {
    match load(st, authed, label).await {
        Ok(l) => refuse(
            st,
            authed,
            &l,
            StatusCode::CONFLICT,
            Banner::conflict("zone", format!("/zones/{}", l.label), "Reload zone"),
            None,
        ),
        Err(resp) => resp,
    }
}

// ---- handlers ----

async fn list(State(st): State<Shared>, authed: Authed) -> Response {
    zones_page(&st, &authed, StatusCode::OK, None, AddZone::default())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ShowQuery {
    q: String,
    #[serde(rename = "type")]
    kind: String,
    edit: Option<usize>,
}

async fn show(
    State(st): State<Shared>,
    authed: Authed,
    Path(label): Path<String>,
    Query(q): Query<ShowQuery>,
) -> Response {
    let l = match load(&st, &authed, &label).await {
        Ok(l) => l,
        Err(resp) => return resp,
    };
    let form = q
        .edit
        .and_then(|i| l.zone.records.get(i).map(|r| (i, r)))
        .map(|(i, r)| {
            FormView::from_form(
                &l.label,
                Some(i),
                &RecordForm {
                    kind: kind_of(&r.data),
                    name: relative(&r.name, &l.zone.origin),
                    value: value_of(&r.data),
                    ttl: r.ttl.map(|t| t.to_string()).unwrap_or_default(),
                    note: r.note.clone().unwrap_or_default(),
                    ..RecordForm::default()
                },
            )
        });
    zone_response(
        &st,
        &authed,
        &l,
        StatusCode::OK,
        View {
            form,
            q: q.q,
            kind: q.kind,
            ..View::default()
        },
    )
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ZoneForm {
    name: String,
    mname: String,
    rname: String,
}

async fn create(
    State(st): State<Shared>,
    authed: Authed,
    CsrfForm(f): CsrfForm<ZoneForm>,
) -> Response {
    let keep = |f: &ZoneForm| AddZone {
        name: f.name.clone(),
        mname: f.mname.clone(),
        rname: f.rname.clone(),
    };
    let fail = |st: &AppState, status, msg: String| {
        zones_page(
            st,
            &authed,
            status,
            Some(Banner::bad("The zone was not created.", msg)),
            keep(&f),
        )
    };
    let label = f.name.trim().trim_end_matches('.').to_ascii_lowercase();
    // The syncer skips names it cannot serve, so refuse them here.
    let origin = match zone_name(&label) {
        Some((_, n)) if !label.is_empty() => n,
        _ => {
            return fail(
                &st,
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("`{}` is not a valid zone name", f.name.trim()),
            );
        }
    };
    let (mname, rname) = match (
        names::target(&f.mname, &origin),
        names::target(&f.rname, &origin),
    ) {
        (Ok(m), Ok(r)) => (m, r),
        (Err(e), _) | (_, Err(e)) => {
            return fail(&st, StatusCode::UNPROCESSABLE_ENTITY, e.to_string());
        }
    };
    let today = st.writer.today();
    let new = Zone {
        origin: origin.clone(),
        soa: SoaFields {
            mname: mname.clone(),
            rname,
            // A date-style start: `next` moves any date-style serial to today's `YYYYMMDD00`.
            serial: zone::serial::next(1_000_000_000, today),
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
    match st.writer.create_zone(&origin, new).await {
        Ok(SaveOutcome::Saved { .. }) => Redirect::to(&format!("/zones/{label}")).into_response(),
        Ok(SaveOutcome::Conflict { .. }) => fail(
            &st,
            StatusCode::CONFLICT,
            format!("A zone named {label} already exists."),
        ),
        Ok(SaveOutcome::Invalid(issues)) => {
            fail(&st, StatusCode::UNPROCESSABLE_ENTITY, issue_text(&issues))
        }
        Ok(SaveOutcome::NeedsBulkConfirm { .. }) => fail(
            &st,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Unexpected answer from the writer.".into(),
        ),
        Err(e) => {
            let (status, banner) = write_failure(&e);
            zones_page(&st, &authed, status, Some(banner), keep(&f))
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RecordForm {
    index: u64,
    #[serde(rename = "type")]
    kind: String,
    name: String,
    value: String,
    ttl: String,
    note: String,
}

/// Save `zone` made from `l` by one change. `form` is shown again when the save is refused.
async fn commit(
    st: &AppState,
    authed: &Authed,
    l: Loaded,
    zone: Zone,
    confirm_bulk: bool,
    again: Option<Confirm>,
    form: Option<FormView>,
) -> Response {
    let today = st.writer.today();
    match st
        .writer
        .save_zone(&l.name, zone, l.index, confirm_bulk, today)
        .await
    {
        Ok(SaveOutcome::Saved { .. }) => {
            Redirect::to(&format!("/zones/{}", l.label)).into_response()
        }
        Ok(SaveOutcome::Conflict { .. }) => conflict(st, authed, &l.label).await,
        Ok(SaveOutcome::NeedsBulkConfirm { removed, total }) => {
            let Some(again) = again else {
                return refuse(
                    st,
                    authed,
                    &l,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Banner::bad("Not saved.", "Unexpected answer from the writer."),
                    form,
                );
            };
            refuse(
                st,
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
        Ok(SaveOutcome::Invalid(issues)) => refuse(
            st,
            authed,
            &l,
            StatusCode::UNPROCESSABLE_ENTITY,
            Banner::bad("Not saved.", issue_text(&issues)),
            form,
        ),
        Err(e) => {
            let (status, banner) = write_failure(&e);
            refuse(st, authed, &l, status, banner, form)
        }
    }
}

async fn add_record(
    State(st): State<Shared>,
    authed: Authed,
    Path(label): Path<String>,
    CsrfForm(f): CsrfForm<RecordForm>,
) -> Response {
    save_record(&st, &authed, &label, None, f).await
}

async fn edit_record(
    State(st): State<Shared>,
    authed: Authed,
    Path((label, idx)): Path<(String, usize)>,
    CsrfForm(f): CsrfForm<RecordForm>,
) -> Response {
    save_record(&st, &authed, &label, Some(idx), f).await
}

async fn save_record(
    st: &AppState,
    authed: &Authed,
    label: &str,
    idx: Option<usize>,
    f: RecordForm,
) -> Response {
    let l = match load(st, authed, label).await {
        Ok(l) => l,
        Err(resp) => return resp,
    };
    if f.index != l.index {
        return conflict(st, authed, &l.label).await;
    }
    let form = FormView::from_form(&l.label, idx, &f);
    let invalid = |msg: String| {
        refuse(
            st,
            authed,
            &l,
            StatusCode::UNPROCESSABLE_ENTITY,
            Banner::bad("Not saved.", msg),
            Some(form.clone()),
        )
    };
    let rec = match build_record(&f, &l.zone.origin) {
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
    commit(st, authed, l, zone, false, None, Some(form)).await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct DeleteForm {
    index: u64,
    confirm_bulk: String,
    confirm: String,
}

async fn delete_record(
    State(st): State<Shared>,
    authed: Authed,
    Path((label, idx)): Path<(String, usize)>,
    CsrfForm(f): CsrfForm<DeleteForm>,
) -> Response {
    let l = match load(&st, &authed, &label).await {
        Ok(l) => l,
        Err(resp) => return resp,
    };
    if f.index != l.index {
        return conflict(&st, &authed, &l.label).await;
    }
    let mut zone = l.zone.clone();
    if idx >= zone.records.len() {
        return refuse(
            &st,
            &authed,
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
    commit(&st, &authed, l, zone, bulk, Some(again), None).await
}

async fn delete_zone(
    State(st): State<Shared>,
    authed: Authed,
    Path(label): Path<String>,
    CsrfForm(f): CsrfForm<DeleteForm>,
) -> Response {
    let l = match load(&st, &authed, &label).await {
        Ok(l) => l,
        Err(resp) => return resp,
    };
    if f.index != l.index {
        return conflict(&st, &authed, &l.label).await;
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
        return refuse(&st, &authed, &l, StatusCode::OK, banner, None);
    }
    match st.writer.delete_zone(&l.name, l.index).await {
        Ok(SaveOutcome::Saved { .. }) => Redirect::to("/zones").into_response(),
        Ok(SaveOutcome::Conflict { .. }) => conflict(&st, &authed, &l.label).await,
        Ok(_) => refuse(
            &st,
            &authed,
            &l,
            StatusCode::INTERNAL_SERVER_ERROR,
            Banner::bad("Not deleted.", "Unexpected answer from the writer."),
            None,
        ),
        Err(e) => {
            let (status, banner) = write_failure(&e);
            refuse(&st, &authed, &l, status, banner, None)
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SoaForm {
    index: u64,
    mname: String,
    rname: String,
    refresh: String,
    retry: String,
    expire: String,
    minimum: String,
    ttl: String,
}

async fn save_soa(
    State(st): State<Shared>,
    authed: Authed,
    Path(label): Path<String>,
    CsrfForm(f): CsrfForm<SoaForm>,
) -> Response {
    let l = match load(&st, &authed, &label).await {
        Ok(l) => l,
        Err(resp) => return resp,
    };
    if f.index != l.index {
        return conflict(&st, &authed, &l.label).await;
    }
    let origin = &l.zone.origin;
    let parsed = (|| -> Result<SoaFields, String> {
        Ok(SoaFields {
            mname: names::target(&f.mname, origin).map_err(name_err)?,
            rname: names::target(&f.rname, origin).map_err(name_err)?,
            serial: l.zone.soa.serial,
            refresh: parse_secs("Refresh", &f.refresh)?,
            retry: parse_secs("Retry", &f.retry)?,
            expire: parse_secs("Expire", &f.expire)?,
            minimum: parse_secs("Minimum", &f.minimum)?,
            ttl: parse_secs("Default TTL", &f.ttl)?,
        })
    })();
    match parsed {
        Ok(soa) => {
            let mut zone = l.zone.clone();
            zone.soa = soa;
            commit(&st, &authed, l, zone, false, None, None).await
        }
        Err(msg) => refuse(
            &st,
            &authed,
            &l,
            StatusCode::UNPROCESSABLE_ENTITY,
            Banner::bad("Not saved.", msg),
            None,
        ),
    }
}
