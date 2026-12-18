use std::collections::HashSet;

use super::{BatchRequest, BatchResult};
use crate::errors::ApiError;
use crate::http::api::records::{DnsRecord, RecordInput};

/// Applies a batch to a list of records in Cloudflare's order: deletes, patches, puts, posts.
/// It works on a copy; any failure rejects the whole batch.
pub struct BatchEngine;

impl BatchEngine {
    /// The records after the batch, and what each list did. `build` turns a full record input
    /// into a checked record; its second argument is the input's JSON Pointer.
    pub fn apply(
        records: Vec<DnsRecord>,
        req: &BatchRequest,
        build: impl Fn(&RecordInput, &str) -> Result<DnsRecord, ApiError>,
    ) -> Result<(Vec<DnsRecord>, BatchResult), ApiError> {
        if req.is_empty() {
            return Err(ApiError::invalid("/", "the batch has nothing to do"));
        }
        Self::check_ids(req)?;
        let mut records = records;
        let mut out = BatchResult::default();
        for (i, d) in req.deletes.iter().enumerate() {
            let at = Self::find(&records, &d.id, &format!("/deletes/{i}"))?;
            out.deletes.push(records.remove(at));
        }
        for (i, p) in req.patches.iter().enumerate() {
            let ptr = format!("/patches/{i}");
            let at = Self::find(&records, p.id.as_deref().unwrap_or(""), &ptr)?;
            let next = build(&p.patched(&records[at]), &ptr)?;
            records[at] = next.clone();
            out.patches.push(next);
        }
        for (i, p) in req.puts.iter().enumerate() {
            let ptr = format!("/puts/{i}");
            let at = Self::find(&records, p.id.as_deref().unwrap_or(""), &ptr)?;
            let next = build(p, &ptr)?;
            records[at] = next.clone();
            out.puts.push(next);
        }
        for (i, p) in req.posts.iter().enumerate() {
            let ptr = format!("/posts/{i}");
            if p.id.is_some() {
                return Err(ApiError::invalid(
                    format!("{ptr}/id"),
                    "a new record has no id",
                ));
            }
            let next = build(p, &ptr)?;
            records.push(next.clone());
            out.posts.push(next);
        }
        let made: HashSet<&str> = out
            .patches
            .iter()
            .chain(&out.puts)
            .chain(&out.posts)
            .map(|r| r.id.as_str())
            .collect();
        let twice = |id: &str| records.iter().filter(|r| r.id == id).count() > 1;
        if let Some(dup) = records
            .iter()
            .find(|r| made.contains(r.id.as_str()) && twice(&r.id))
        {
            return Err(ApiError::Conflict(format!(
                "{} {} {} would be there twice",
                dup.name, dup.kind, dup.content
            )));
        }
        Ok((records, out))
    }

    /// Every id names one record once across deletes, patches and puts.
    fn check_ids(req: &BatchRequest) -> Result<(), ApiError> {
        let mut seen = HashSet::new();
        let ids = req
            .deletes
            .iter()
            .enumerate()
            .map(|(i, d)| (format!("/deletes/{i}/id"), Some(d.id.as_str())))
            .chain(
                req.patches
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (format!("/patches/{i}/id"), p.id.as_deref())),
            )
            .chain(
                req.puts
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (format!("/puts/{i}/id"), p.id.as_deref())),
            );
        for (ptr, id) in ids {
            let Some(id) = id.filter(|s| !s.is_empty()) else {
                return Err(ApiError::invalid(ptr, "id is required"));
            };
            if !seen.insert(id) {
                return Err(ApiError::invalid(
                    ptr,
                    format!("record {id} is named twice in one batch"),
                ));
            }
        }
        Ok(())
    }

    /// The position of the editable record `id`. A missing id is a 404: the record changed or
    /// is gone.
    fn find(records: &[DnsRecord], id: &str, ptr: &str) -> Result<usize, ApiError> {
        let at = records.iter().position(|r| r.id == id).ok_or_else(|| {
            ApiError::NotFound(format!("{ptr}: no record {id}; it changed or is gone"))
        })?;
        if records[at].read_only {
            return Err(ApiError::invalid(
                format!("{ptr}/id"),
                format!("record {id} is read-only"),
            ));
        }
        Ok(at)
    }
}
