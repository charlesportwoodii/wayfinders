use std::sync::Arc;

use crate::errors::ApiError;
use crate::http::api::batch::{BatchEngine, BatchRequest, BatchResult, RecordRef, SaveLoop};
use crate::http::api::records::{
    DnsRecord, OverrideLines, RecordInput, RecordMapper, RecordsQuery,
};
use crate::http::api::{ApiState, Bearer, Envelope, ResultInfo};
use crate::overrides::Overrides;
use crate::store::SaveOutcome;
use crate::tokens::Access;

/// The override routes of the API: one record per name and address over the hosts-format
/// list stored under `overrides`.
pub struct OverrideApiService {
    state: Arc<ApiState>,
}

impl OverrideApiService {
    const KEY: &'static str = "overrides";

    pub fn new(state: Arc<ApiState>) -> OverrideApiService {
        OverrideApiService { state }
    }

    pub async fn list(
        &self,
        b: &Bearer,
        q: RecordsQuery,
    ) -> Result<Envelope<Vec<DnsRecord>>, ApiError> {
        Self::allowed(b, Access::Read)?;
        let (list, index) = self.read().await?;
        let filter = q.filter();
        let all: Vec<DnsRecord> = RecordMapper::from_overrides(&list)
            .into_iter()
            .filter(|r| filter.keep(r))
            .collect();
        let (items, info) = q.paging().slice(&all)?;
        let info = ResultInfo {
            modify_index: index,
            ..info
        };
        Ok(Envelope::list(items, info)
            .with_etag(index)
            .marked_local(index.is_none()))
    }

    pub async fn record(&self, b: &Bearer, id: &str) -> Result<Envelope<DnsRecord>, ApiError> {
        Self::allowed(b, Access::Read)?;
        let (list, index) = self.read().await?;
        let r = RecordMapper::from_overrides(&list)
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| ApiError::NotFound(format!("no override {id}")))?;
        Ok(Envelope::ok(r)
            .with_etag(index)
            .marked_local(index.is_none()))
    }

    pub async fn batch(
        &self,
        b: &Bearer,
        if_match: Option<u64>,
        req: BatchRequest,
    ) -> Result<Envelope<BatchResult>, ApiError> {
        Self::allowed(b, Access::Write)?;
        let (out, index) = SaveLoop::run(if_match, || self.try_batch(if_match, &req)).await?;
        Ok(Envelope::ok(out).with_etag(Some(index)))
    }

    pub async fn post(
        &self,
        b: &Bearer,
        if_match: Option<u64>,
        input: RecordInput,
        confirm: bool,
    ) -> Result<Envelope<DnsRecord>, ApiError> {
        let out = self
            .batch(b, if_match, BatchRequest::post(input, confirm))
            .await?;
        out.map_result(|r| r.posts.into_iter().next())
    }

    pub async fn patch(
        &self,
        b: &Bearer,
        id: &str,
        if_match: Option<u64>,
        input: RecordInput,
        confirm: bool,
    ) -> Result<Envelope<DnsRecord>, ApiError> {
        let out = self
            .batch(b, if_match, BatchRequest::patch(id, input, confirm))
            .await?;
        out.map_result(|r| r.patches.into_iter().next())
    }

    pub async fn put(
        &self,
        b: &Bearer,
        id: &str,
        if_match: Option<u64>,
        input: RecordInput,
        confirm: bool,
    ) -> Result<Envelope<DnsRecord>, ApiError> {
        let out = self
            .batch(b, if_match, BatchRequest::put(id, input, confirm))
            .await?;
        out.map_result(|r| r.puts.into_iter().next())
    }

    pub async fn delete(
        &self,
        b: &Bearer,
        id: &str,
        if_match: Option<u64>,
        confirm: bool,
    ) -> Result<Envelope<RecordRef>, ApiError> {
        let out = self
            .batch(b, if_match, BatchRequest::delete(id, confirm))
            .await?;
        out.map_result(|r| r.deletes.into_iter().next().map(|d| RecordRef { id: d.id }))
    }

    /// One CAS cycle of a batch: `Ok(None)` when another save got in first.
    async fn try_batch(
        &self,
        if_match: Option<u64>,
        req: &BatchRequest,
    ) -> Result<Option<(BatchResult, u64)>, ApiError> {
        let (old, index) = self.read_live().await?;
        if if_match.is_some_and(|m| m != index) {
            return Err(ApiError::Precondition);
        }
        let (after, out) = BatchEngine::apply(
            RecordMapper::from_overrides(&old),
            req,
            RecordMapper::to_override,
        )?;
        let next = OverrideLines::rebuild(&old, &after)?;
        match self
            .state
            .writer
            .save_overrides(&next, index, req.confirm_bulk)
            .await?
        {
            SaveOutcome::Saved { index } => Ok(Some((out, index))),
            SaveOutcome::Conflict { .. } => Ok(None),
            SaveOutcome::NeedsBulkConfirm { .. } => Err(ApiError::NeedsConfirm(
                "this change empties the override list; send it again with confirm_empty".into(),
            )),
            other => {
                Err(ApiError::from_outcome(other).unwrap_or(ApiError::Internal("not saved".into())))
            }
        }
    }

    /// The list from Consul and its index; a missing key is an empty list at index 0.
    async fn read_live(&self) -> Result<(Overrides, u64), ApiError> {
        match self.state.writer.read(Self::KEY).await? {
            None => Ok((Overrides::default(), 0)),
            Some((bytes, index)) => {
                let text = String::from_utf8(bytes)
                    .map_err(|_| ApiError::Internal("stored overrides are not text".into()))?;
                let list = Overrides::parse(&text).map_err(|e| {
                    ApiError::Internal(format!("stored overrides can't be read: {e}"))
                })?;
                Ok((list, index))
            }
        }
    }

    /// The list from Consul, or from the local copy with no index while Consul is down.
    async fn read(&self) -> Result<(Overrides, Option<u64>), ApiError> {
        match self.read_live().await {
            Ok((l, i)) => Ok((l, Some(i))),
            Err(ApiError::Unavailable) => Ok((self.state.snapshot.load().overrides.clone(), None)),
            Err(e) => Err(e),
        }
    }

    fn allowed(b: &Bearer, access: Access) -> Result<(), ApiError> {
        if b.token.scopes.can_overrides(access) {
            Ok(())
        } else {
            Err(ApiError::Forbidden)
        }
    }
}
