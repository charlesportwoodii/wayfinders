use axum::extract::{Path, Query, State};
use axum::response::Response;

use super::ZonePageService;
use super::forms::{DeleteForm, RecordForm, ShowQuery, SoaForm, ZoneForm};
use crate::http::ui::{Authed, CsrfForm, Shared};

pub(super) async fn list(State(st): State<Shared>, authed: Authed) -> Response {
    ZonePageService::new(st).list(&authed)
}

pub(super) async fn show(
    State(st): State<Shared>,
    authed: Authed,
    Path(label): Path<String>,
    Query(q): Query<ShowQuery>,
) -> Response {
    ZonePageService::new(st).show(&authed, &label, q).await
}

pub(super) async fn create(
    State(st): State<Shared>,
    authed: Authed,
    CsrfForm(f): CsrfForm<ZoneForm>,
) -> Response {
    ZonePageService::new(st).create(&authed, f).await
}

pub(super) async fn add_record(
    State(st): State<Shared>,
    authed: Authed,
    Path(label): Path<String>,
    CsrfForm(f): CsrfForm<RecordForm>,
) -> Response {
    ZonePageService::new(st)
        .add_record(&authed, &label, f)
        .await
}

pub(super) async fn edit_record(
    State(st): State<Shared>,
    authed: Authed,
    Path((label, idx)): Path<(String, usize)>,
    CsrfForm(f): CsrfForm<RecordForm>,
) -> Response {
    ZonePageService::new(st)
        .edit_record(&authed, &label, idx, f)
        .await
}

pub(super) async fn delete_record(
    State(st): State<Shared>,
    authed: Authed,
    Path((label, idx)): Path<(String, usize)>,
    CsrfForm(f): CsrfForm<DeleteForm>,
) -> Response {
    ZonePageService::new(st)
        .delete_record(&authed, &label, idx, f)
        .await
}

pub(super) async fn delete_zone(
    State(st): State<Shared>,
    authed: Authed,
    Path(label): Path<String>,
    CsrfForm(f): CsrfForm<DeleteForm>,
) -> Response {
    ZonePageService::new(st)
        .delete_zone(&authed, &label, f)
        .await
}

pub(super) async fn save_soa(
    State(st): State<Shared>,
    authed: Authed,
    Path(label): Path<String>,
    CsrfForm(f): CsrfForm<SoaForm>,
) -> Response {
    ZonePageService::new(st).save_soa(&authed, &label, f).await
}
