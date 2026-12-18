use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use hickory_proto::rr::RData;
use hickory_proto::rr::rdata::NS;

use super::{CreateZoneBody, ZoneBody, ZoneId, ZonePatch};
use crate::errors::{ApiError, ConsulError, WriteError};
use crate::http::api::batch::{BatchEngine, BatchRequest, BatchResult, RecordRef, SaveLoop};
use crate::http::api::records::{DnsRecord, RecordInput, RecordMapper, RecordsQuery};
use crate::http::api::{ApiState, Bearer, Envelope, Paging, ResultInfo};
use crate::store::SaveOutcome;
use crate::tokens::Access;
use crate::zone::{SoaFields, SoaSerial, Zone, ZoneRecord};

/// The zone routes of the API. Reads go to Consul; while Consul is down they come from the
/// local copy without a modify index. Writes go through the writer with CAS.
pub struct ZoneApiService {
    state: Arc<ApiState>,
}

impl ZoneApiService {
    pub fn new(state: Arc<ApiState>) -> ZoneApiService {
        ZoneApiService { state }
    }

    pub async fn list(
        &self,
        b: &Bearer,
        q: Paging,
        name: Option<String>,
    ) -> Result<Envelope<Vec<ZoneBody>>, ApiError> {
        if !b.token.scopes.any_zones() {
            return Err(ApiError::Forbidden);
        }
        let (mut zones, local) = match self.state.writer.list_indexed("zones/").await {
            Ok(all) => {
                let zones = all
                    .into_iter()
                    .filter_map(|(key, value, index)| {
                        let id = ZoneId::parse(key.strip_prefix("zones/")?).ok()?;
                        let text = String::from_utf8(value).ok()?;
                        let z = Zone::parse(&id.name.to_ascii(), &text).ok()?;
                        Some(ZoneBody::of(&z, Some(index)))
                    })
                    .collect::<Vec<_>>();
                (zones, false)
            }
            Err(e) => {
                Self::only_when_down(e)?;
                let snap = self.state.snapshot.load();
                (
                    snap.zones.values().map(|z| ZoneBody::of(z, None)).collect(),
                    true,
                )
            }
        };
        zones.retain(|z| {
            ZoneId::parse(&z.name).is_ok_and(|id| b.token.scopes.can_zone(&id.name, Access::Read))
        });
        if let Some(n) = name {
            let n = n.trim().trim_end_matches('.').to_ascii_lowercase();
            zones.retain(|z| z.name == n);
        }
        zones.sort_by(|a, b| a.name.cmp(&b.name));
        let (items, info) = q.slice(&zones)?;
        Ok(Envelope::list(items, info).marked_local(local))
    }

    pub async fn create(
        &self,
        b: &Bearer,
        body: CreateZoneBody,
    ) -> Result<Envelope<ZoneBody>, ApiError> {
        if !b.token.scopes.can_all_zones(Access::Write) {
            return Err(ApiError::Forbidden);
        }
        let id = ZoneId::parse(&body.name).map_err(|_| {
            ApiError::invalid("/name", format!("`{}` is not a zone name", body.name))
        })?;
        if body.soa.mname.is_none() || body.soa.rname.is_none() {
            return Err(ApiError::invalid(
                "/soa",
                "soa.mname and soa.rname are required",
            ));
        }
        let today = self.state.writer.today();
        let defaults = SoaFields {
            mname: id.name.clone(),
            rname: id.name.clone(),
            serial: SoaSerial::next(1_000_000_000, today),
            refresh: 3600,
            retry: 900,
            expire: 1_209_600,
            minimum: 300,
            ttl: 300,
        };
        let soa = body.soa.apply(&defaults, &id.name, "/soa")?;
        let zone = Zone {
            origin: id.name.clone(),
            records: vec![ZoneRecord {
                name: id.name.clone(),
                ttl: None,
                data: RData::NS(NS(soa.mname.clone())),
                note: None,
            }],
            soa,
            raw: vec![],
        };
        match self.state.writer.create_zone(&id.name, zone.clone()).await {
            Ok(SaveOutcome::Saved { index }) => {
                Ok(Envelope::ok(ZoneBody::of(&zone, Some(index))).with_etag(Some(index)))
            }
            Ok(SaveOutcome::Conflict { .. }) => Err(ApiError::Conflict(format!(
                "a zone named {} already exists",
                id.label
            ))),
            Ok(other) => Err(ApiError::from_outcome(other)
                .unwrap_or(ApiError::Internal("zone not created".into()))),
            Err(WriteError::Bad(m)) => Err(ApiError::invalid("/name", m)),
            Err(e) => Err(e.into()),
        }
    }

    pub async fn get(&self, b: &Bearer, zone_id: &str) -> Result<Envelope<ZoneBody>, ApiError> {
        let id = self.allowed(b, zone_id, Access::Read)?;
        let (zone, index) = self.read(&id).await?;
        Ok(Envelope::ok(ZoneBody::of(&zone, index))
            .with_etag(index)
            .marked_local(index.is_none()))
    }

    pub async fn patch(
        &self,
        b: &Bearer,
        zone_id: &str,
        if_match: Option<u64>,
        body: ZonePatch,
    ) -> Result<Envelope<ZoneBody>, ApiError> {
        let id = self.allowed(b, zone_id, Access::Write)?;
        if body.soa.is_empty() {
            return Err(ApiError::invalid(
                "/soa",
                "give at least one SOA field to change",
            ));
        }
        let (zone, index) = SaveLoop::run(if_match, || async {
            let (mut zone, index) = self.read_live(&id, if_match).await?;
            zone.soa = body.soa.apply(&zone.soa, &id.name, "/soa")?;
            self.save(&id, zone, index, false).await
        })
        .await?;
        Ok(Envelope::ok(ZoneBody::of(&zone, Some(index))).with_etag(Some(index)))
    }

    pub async fn records(
        &self,
        b: &Bearer,
        zone_id: &str,
        q: RecordsQuery,
    ) -> Result<Envelope<Vec<DnsRecord>>, ApiError> {
        let id = self.allowed(b, zone_id, Access::Read)?;
        let (zone, index) = self.read(&id).await?;
        let filter = q.filter();
        let all: Vec<DnsRecord> = RecordMapper::from_zone(&zone)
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

    pub async fn record(
        &self,
        b: &Bearer,
        zone_id: &str,
        record_id: &str,
    ) -> Result<Envelope<DnsRecord>, ApiError> {
        let id = self.allowed(b, zone_id, Access::Read)?;
        let (zone, index) = self.read(&id).await?;
        let r = RecordMapper::from_zone(&zone)
            .into_iter()
            .find(|r| r.id == record_id)
            .ok_or_else(|| ApiError::NotFound(format!("no record {record_id} in {}", id.label)))?;
        Ok(Envelope::ok(r)
            .with_etag(index)
            .marked_local(index.is_none()))
    }

    pub async fn batch(
        &self,
        b: &Bearer,
        zone_id: &str,
        if_match: Option<u64>,
        req: BatchRequest,
    ) -> Result<Envelope<BatchResult>, ApiError> {
        let id = self.allowed(b, zone_id, Access::Write)?;
        let (out, index) = SaveLoop::run(if_match, || self.try_batch(&id, if_match, &req)).await?;
        Ok(Envelope::ok(out).with_etag(Some(index)))
    }

    pub async fn post(
        &self,
        b: &Bearer,
        zone_id: &str,
        if_match: Option<u64>,
        input: RecordInput,
        confirm: bool,
    ) -> Result<Envelope<DnsRecord>, ApiError> {
        let out = self
            .batch(b, zone_id, if_match, BatchRequest::post(input, confirm))
            .await?;
        out.map_result(|r| r.posts.into_iter().next())
    }

    pub async fn patch_record(
        &self,
        b: &Bearer,
        zone_id: &str,
        record_id: &str,
        if_match: Option<u64>,
        input: RecordInput,
        confirm: bool,
    ) -> Result<Envelope<DnsRecord>, ApiError> {
        let out = self
            .batch(
                b,
                zone_id,
                if_match,
                BatchRequest::patch(record_id, input, confirm),
            )
            .await?;
        out.map_result(|r| r.patches.into_iter().next())
    }

    pub async fn put_record(
        &self,
        b: &Bearer,
        zone_id: &str,
        record_id: &str,
        if_match: Option<u64>,
        input: RecordInput,
        confirm: bool,
    ) -> Result<Envelope<DnsRecord>, ApiError> {
        let out = self
            .batch(
                b,
                zone_id,
                if_match,
                BatchRequest::put(record_id, input, confirm),
            )
            .await?;
        out.map_result(|r| r.puts.into_iter().next())
    }

    pub async fn delete_record(
        &self,
        b: &Bearer,
        zone_id: &str,
        record_id: &str,
        if_match: Option<u64>,
        confirm: bool,
    ) -> Result<Envelope<RecordRef>, ApiError> {
        let out = self
            .batch(
                b,
                zone_id,
                if_match,
                BatchRequest::delete(record_id, confirm),
            )
            .await?;
        out.map_result(|r| r.deletes.into_iter().next().map(|d| RecordRef { id: d.id }))
    }

    /// One CAS cycle of a batch: `Ok(None)` when another save got in first.
    async fn try_batch(
        &self,
        id: &ZoneId,
        if_match: Option<u64>,
        req: &BatchRequest,
    ) -> Result<Option<(BatchResult, u64)>, ApiError> {
        let (mut zone, index) = self.read_live(id, if_match).await?;
        let origin = zone.origin.clone();
        // Every stored record and every record the batch builds, by id. Records with the same
        // id but a different TTL or comment stay apart: reassembly takes the exact match.
        let built: RefCell<HashMap<String, Vec<(DnsRecord, ZoneRecord)>>> =
            RefCell::new(HashMap::new());
        for r in &zone.records {
            let d = RecordMapper::from_zone_record(r);
            built
                .borrow_mut()
                .entry(d.id.clone())
                .or_default()
                .push((d, r.clone()));
        }
        let (after, out) = BatchEngine::apply(RecordMapper::from_zone(&zone), req, |input, at| {
            let zr = RecordMapper::to_zone_record(input, &origin, at)?;
            let dr = RecordMapper::from_zone_record(&zr);
            built
                .borrow_mut()
                .entry(dr.id.clone())
                .or_default()
                .push((dr.clone(), zr));
            Ok(dr)
        })?;
        let mut built = built.into_inner();
        zone.records = after
            .iter()
            .filter(|r| !r.read_only)
            .filter_map(|r| {
                let list = built.get_mut(&r.id)?;
                let at = list.iter().position(|(d, _)| d == r)?;
                Some(list.remove(at).1)
            })
            .collect();
        Ok(self
            .save(id, zone, index, req.confirm_bulk)
            .await?
            .map(|(_, i)| (out, i)))
    }

    /// Saves `zone` from `index`. `Ok(None)` is a lost CAS.
    async fn save(
        &self,
        id: &ZoneId,
        zone: Zone,
        index: u64,
        confirm: bool,
    ) -> Result<Option<(Zone, u64)>, ApiError> {
        let today = self.state.writer.today();
        let mut saved = zone.clone();
        saved.bump_serial(today);
        match self
            .state
            .writer
            .save_zone(&id.name, zone, index, confirm, today)
            .await?
        {
            SaveOutcome::Saved { index } => Ok(Some((saved, index))),
            SaveOutcome::Conflict { .. } => Ok(None),
            other => {
                Err(ApiError::from_outcome(other).unwrap_or(ApiError::Internal("not saved".into())))
            }
        }
    }

    /// The zone from Consul, and its index. A moved `If-Match` index is a 412.
    async fn read_live(&self, id: &ZoneId, if_match: Option<u64>) -> Result<(Zone, u64), ApiError> {
        let (bytes, index) = self
            .state
            .writer
            .read(&id.key())
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("no zone named {}", id.label)))?;
        if if_match.is_some_and(|m| m != index) {
            return Err(ApiError::Precondition);
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| ApiError::Internal("stored zone is not text".into()))?;
        let zone = Zone::parse(&id.name.to_ascii(), &text)
            .map_err(|e| ApiError::Internal(format!("stored zone can't be read: {e}")))?;
        Ok((zone, index))
    }

    /// The zone from Consul, or from the local copy with no index while Consul is down.
    async fn read(&self, id: &ZoneId) -> Result<(Zone, Option<u64>), ApiError> {
        match self.read_live(id, None).await {
            Ok((z, i)) => Ok((z, Some(i))),
            Err(ApiError::Unavailable) => {
                let snap = self.state.snapshot.load();
                let z = snap
                    .zones
                    .get(&id.name)
                    .cloned()
                    .ok_or_else(|| ApiError::NotFound(format!("no zone named {}", id.label)))?;
                Ok((z, None))
            }
            Err(e) => Err(e),
        }
    }

    /// The zone a path names, when the token may touch it with `access`.
    fn allowed(&self, b: &Bearer, zone_id: &str, access: Access) -> Result<ZoneId, ApiError> {
        let id = ZoneId::parse(zone_id)?;
        if !b.token.scopes.can_zone(&id.name, access) {
            return Err(ApiError::Forbidden);
        }
        Ok(id)
    }

    /// Passes a Consul outage through as `Ok`, every other error as itself.
    fn only_when_down(e: WriteError) -> Result<(), ApiError> {
        match e {
            WriteError::Consul(ConsulError::Denied(_)) | WriteError::Bad(_) => Err(e.into()),
            WriteError::Consul(_) => Ok(()),
        }
    }
}
