//! Streaming worker bulk export pipeline (`NW-14`, NWS-A9, SEC-B2, SEC-B8).
//!
//! Pages workers deterministically from `WorkerRepository::list_for_export` (or
//! filters through Tantivy search when `query` is supplied), evaluates per-record
//! ABAC visibility and obligations, applies `MaskingProfile`, streams encoded
//! JSONL/CSV/TSV records into a temporary spool file, and streams that file into
//! [`ArtifactStore::put_stream`](crate::bulk::store::ArtifactStore::put_stream) so memory remains bounded by one page.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use authentication_verifier::{Claims, MaskPlan};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::compliance::disclosure::AccessContext;
use crate::db::WorkerRepository;
use crate::models::Worker;
use crate::search::SearchEngine;
use crate::{Error, Result};

use super::csv::CsvExportWriter;
use super::store::ArtifactStore;
use super::{BulkFormat, EXPORT_PAGE_SIZE, MAX_EXPORT_ROWS, MaskingProfile, jsonl};

/// Non-secret caller identity/attributes captured on `POST /api/workers/export`
/// so the background worker evaluates the exact same per-record ABAC policy
/// rules as single-record reads without storing bearer credentials in `bulk_jobs`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CallerSnapshot {
    /// Subject identifier (`claims.sub`).
    pub sub: String,
    /// Subject ABAC attributes (`claims.attrs`).
    #[serde(default)]
    pub attrs: BTreeMap<String, Vec<String>>,
}

impl CallerSnapshot {
    /// Capture non-secret ABAC fields from verified token claims.
    #[must_use]
    pub fn from_claims(claims: &Claims) -> Self {
        Self {
            sub: claims.sub.clone(),
            attrs: claims.attrs.clone(),
        }
    }

    /// Reconstruct `Claims` with empty non-ABAC metadata for offline policy evaluation.
    #[must_use]
    pub fn to_abac_claims(&self) -> Claims {
        Claims {
            sub: self.sub.clone(),
            email: String::new(),
            name: String::new(),
            iss: String::new(),
            aud: String::new(),
            exp: i64::MAX,
            iat: 0,
            nbf: None,
            sid: String::new(),
            scope: Vec::new(),
            roles: Vec::new(),
            attrs: self.attrs.clone(),
        }
    }
}

/// Serializable snapshot of [`AccessContext`] captured when an export job is
/// submitted so `EXPORT` audit rows record `purpose_of_use`, `recipient`,
/// `destination`, `cross_border`, and resolved client IP.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExportAccessSnapshot {
    /// Normalised purpose of use.
    pub purpose: String,
    /// Declared outward recipient, if any.
    pub recipient: Option<String>,
    /// Declared destination region, if any.
    pub destination: Option<String>,
    /// Resolved client IP string, if any.
    pub client_ip: Option<String>,
}

impl ExportAccessSnapshot {
    /// Capture the request's extracted [`AccessContext`].
    #[must_use]
    pub fn from_access(access: &AccessContext) -> Self {
        Self {
            purpose: access.purpose.clone(),
            recipient: access.recipient.clone(),
            destination: access.destination.clone(),
            client_ip: access.client.map(|ip| ip.to_string()),
        }
    }

    /// Rebuild an [`AccessContext`] for JSON metadata serialization.
    #[must_use]
    pub fn to_access_context(&self) -> AccessContext {
        AccessContext {
            purpose: self.purpose.clone(),
            recipient: self.recipient.clone(),
            destination: self.destination.clone(),
            client: self.client_ip.as_deref().and_then(|s| s.parse().ok()),
        }
    }
}

/// Parameters controlling a bulk worker export run.
#[derive(Debug, Clone)]
pub struct ExportParams {
    /// Optional search query string; uses `SearchEngine` when set and non-blank.
    pub query: Option<String>,
    /// Maximum number of source rows scanned (`MAX_EXPORT_ROWS` ceiling).
    pub limit: u64,
    /// Starting offset.
    pub offset: u64,
    /// Masking profile (`Masked` default; `Full` requires elevated authorisation).
    pub masking_profile: MaskingProfile,
    /// Whether inactive and soft-deleted records are included (`false` default; elevated).
    pub include_soft_deleted: bool,
    /// Output format (`Jsonl` default, `Csv`, or `Tsv`).
    pub format: BulkFormat,
    /// Caller ABAC snapshot captured at submit time, if authenticated.
    pub caller: Option<CallerSnapshot>,
    /// Request disclosure-audit snapshot captured at submit time, if any.
    pub access: Option<ExportAccessSnapshot>,
}

impl Default for ExportParams {
    fn default() -> Self {
        Self {
            query: None,
            limit: MAX_EXPORT_ROWS,
            offset: 0,
            masking_profile: MaskingProfile::Masked,
            include_soft_deleted: false,
            format: BulkFormat::Jsonl,
            caller: None,
            access: None,
        }
    }
}

/// Outcome counters from streaming an export run.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ExportOutcome {
    /// Number of worker records serialized into the export artifact.
    pub rows_exported: u64,
    /// Number of records withheld because per-record ABAC denied `Action::Read`.
    pub rows_omitted_by_abac: u64,
}

/// Whether an export request requires elevated authorisation (`Action::Destructive`).
#[must_use]
pub fn export_requires_elevation(profile: MaskingProfile, include_soft_deleted: bool) -> bool {
    profile.is_full() || include_soft_deleted
}

/// Clamp a caller-supplied export `limit` to [`MAX_EXPORT_ROWS`] (`SEC-B2`).
#[must_use]
pub fn clamp_export_limit(requested: u64) -> u64 {
    requested.min(MAX_EXPORT_ROWS)
}

/// Apply both [`MaskingProfile`] and per-record ABAC obligations so a bulk
/// export never reveals more than the caller can read one record at a time.
#[must_use]
pub fn apply_export_masking(
    worker: &Worker,
    profile: MaskingProfile,
    obligations: &[String],
) -> Worker {
    let mut plan = MaskPlan::from_obligations(obligations);
    if profile == MaskingProfile::Masked {
        plan = plan.with_mask_all();
    }
    crate::privacy::mask_worker_with_plan(worker, &plan)
}

struct SpooledExport {
    path: PathBuf,
}

impl SpooledExport {
    fn reserve() -> Self {
        Self {
            path: std::env::temp_dir().join(format!("worker-bulk-export-{}.part", Uuid::new_v4())),
        }
    }
}

impl Drop for SpooledExport {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

enum ExportWriter {
    Jsonl(BufWriter<File>),
    Csv(Box<CsvExportWriter<BufWriter<File>>>),
}

impl ExportWriter {
    fn open(path: &PathBuf, format: BulkFormat) -> Result<Self> {
        let file = File::create(path)
            .map_err(|e| Error::Internal(format!("create export spool file: {e}")))?;
        let buffered = BufWriter::new(file);
        match format.delimiter() {
            None => Ok(Self::Jsonl(buffered)),
            Some(delim) => Ok(Self::Csv(Box::new(CsvExportWriter::new(buffered, delim)?))),
        }
    }

    fn write_worker(&mut self, worker: &Worker) -> Result<()> {
        match self {
            Self::Jsonl(w) => jsonl::write_line(w, worker),
            Self::Csv(w) => w.write_worker(worker),
        }
    }

    fn flush(self) -> Result<()> {
        let mut inner = match self {
            Self::Jsonl(w) => w,
            Self::Csv(w) => w.finish()?,
        };
        inner
            .flush()
            .map_err(|e| Error::Internal(format!("flush export spool file: {e}")))
    }
}

/// Stream matching workers to `store` under `artifact_key`, evaluating
/// `eval_abac` per record and masking with `params.masking_profile`.
///
/// Memory stays bounded to a single database page regardless of workforce size
/// by spooling encoded records to disk and uploading via [`ArtifactStore::put_stream`].
///
/// # Errors
///
/// Returns an error if repository/search queries fail, temp-file I/O or format
/// serialization fails, or [`ArtifactStore::put_stream`] fails.
pub async fn stream_export_to_store<F>(
    repo: &dyn WorkerRepository,
    search_engine: Option<&SearchEngine>,
    store: &dyn ArtifactStore,
    artifact_key: &str,
    params: &ExportParams,
    mut eval_abac: F,
) -> Result<(String, ExportOutcome)>
where
    F: FnMut(&Worker) -> Option<Vec<String>>,
{
    let spool = SpooledExport::reserve();
    let mut writer = ExportWriter::open(&spool.path, params.format)?;
    let mut outcome = ExportOutcome::default();
    let effective_limit = clamp_export_limit(params.limit);

    if effective_limit > 0 {
        if let Some(q) = params.query.as_ref().filter(|q| !q.trim().is_empty()) {
            let engine = search_engine.ok_or_else(|| {
                Error::Internal("search engine unavailable for filtered export".to_string())
            })?;
            let total_needed = usize::try_from(params.offset.saturating_add(effective_limit))
                .unwrap_or(100_000)
                .clamp(1, 100_000);
            let ids = engine.search(q, total_needed)?;
            let skip = usize::try_from(params.offset).unwrap_or(usize::MAX);
            let take = usize::try_from(effective_limit).unwrap_or(usize::MAX);
            for id_str in ids.into_iter().skip(skip).take(take) {
                let Ok(id) = Uuid::parse_str(&id_str) else {
                    continue;
                };
                if let Some(worker) = repo.get_by_id(&id).await? {
                    write_filtered_worker(
                        &mut writer,
                        &worker,
                        params.masking_profile,
                        &mut eval_abac,
                        &mut outcome,
                    )?;
                }
            }
        } else {
            let mut cursor_offset = params.offset;
            let mut remaining = effective_limit;
            while remaining > 0 {
                let page_limit = remaining.min(EXPORT_PAGE_SIZE);
                let page = repo
                    .list_for_export(params.include_soft_deleted, page_limit, cursor_offset)
                    .await?;
                let fetched = u64::try_from(page.len()).unwrap_or(u64::MAX);
                for worker in &page {
                    write_filtered_worker(
                        &mut writer,
                        worker,
                        params.masking_profile,
                        &mut eval_abac,
                        &mut outcome,
                    )?;
                }
                if fetched < page_limit {
                    break;
                }
                remaining = remaining.saturating_sub(fetched);
                cursor_offset = cursor_offset.saturating_add(fetched);
            }
        }
    }

    writer.flush()?;

    let mut file = tokio::fs::File::open(&spool.path)
        .await
        .map_err(|e| Error::Internal(format!("open export spool file for upload: {e}")))?;
    let result_url = store.put_stream(artifact_key, &mut file).await?;
    Ok((result_url, outcome))
}

fn write_filtered_worker<F>(
    writer: &mut ExportWriter,
    worker: &Worker,
    profile: MaskingProfile,
    eval_abac: &mut F,
    outcome: &mut ExportOutcome,
) -> Result<()>
where
    F: FnMut(&Worker) -> Option<Vec<String>>,
{
    let Some(obligations) = eval_abac(worker) else {
        outcome.rows_omitted_by_abac += 1;
        return Ok(());
    };
    let masked = apply_export_masking(worker, profile, &obligations);
    writer.write_worker(&masked)?;
    outcome.rows_exported += 1;
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{
        MAX_EXPORT_ROWS, MaskingProfile, apply_export_masking, clamp_export_limit,
        export_requires_elevation,
    };
    use crate::models::{Gender, HumanName, Worker};

    #[test]
    fn clamp_export_limit_caps_at_max_export_rows() {
        assert_eq!(clamp_export_limit(0), 0);
        assert_eq!(clamp_export_limit(42), 42);
        assert_eq!(clamp_export_limit(MAX_EXPORT_ROWS + 500), MAX_EXPORT_ROWS);
    }

    #[test]
    fn elevation_gate_triggers_only_on_full_or_soft_deleted() {
        assert!(!export_requires_elevation(MaskingProfile::Masked, false));
        assert!(export_requires_elevation(MaskingProfile::Full, false));
        assert!(export_requires_elevation(MaskingProfile::Masked, true));
        assert!(export_requires_elevation(MaskingProfile::Full, true));
    }

    #[test]
    fn apply_export_masking_honours_both_profile_and_abac_obligations() {
        let mut w = Worker::new(
            HumanName {
                use_type: None,
                family: "Davies".to_string(),
                given: vec!["Sian".to_string()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Female,
        );
        w.tax_id = Some("123-45-6789".to_string());
        w.birth_date = NaiveDate::from_ymd_opt(1985, 4, 12);

        // Default masked export partially redacts tax_id without obligations.
        let default_masked = apply_export_masking(&w, MaskingProfile::Masked, &[]);
        assert_eq!(default_masked.tax_id.as_deref(), Some("***-**-6789"));
        assert_eq!(default_masked.birth_date, w.birth_date);

        // Full profile with an ABAC `mask:demographics` obligation still masks demographics.
        let full_with_abac =
            apply_export_masking(&w, MaskingProfile::Full, &["mask:demographics".to_string()]);
        assert_eq!(full_with_abac.tax_id.as_deref(), Some("123-45-6789"));
        assert_eq!(full_with_abac.gender, Gender::Unknown);
        assert_eq!(full_with_abac.birth_date, None);

        // Masked + ABAC `mask:identifiers` enforces both layers.
        let combined = apply_export_masking(
            &w,
            MaskingProfile::Masked,
            &["mask:identifiers".to_string()],
        );
        assert_eq!(combined.tax_id, None);
    }
}
