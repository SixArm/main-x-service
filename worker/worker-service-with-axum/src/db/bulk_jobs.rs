//! `bulk_jobs` persistence helpers (`agents/share/bulk-import-export.md` §3, NW-14).

use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::convert::offset_to_ts;
use super::to_i64;
use crate::Result;
use crate::bulk::{BulkFormat, BulkKind, JobStatus};
use crate::db::models::{BulkJobRaw, bulk_jobs};

pub use bulk_jobs::Model;

/// Fields needed to enqueue a new bulk job.
#[derive(Debug, Clone)]
pub struct NewBulkJob {
    /// Import or export.
    pub kind: BulkKind,
    /// File format (`jsonl`, `csv`, `tsv`).
    pub format: BulkFormat,
    /// Free-form parameters (filter, masking profile, access/caller snapshots).
    pub params: serde_json::Value,
    /// Acting user pid (bearer `sub`), if any.
    pub actor: Option<String>,
    /// Client-supplied idempotency key, if any.
    pub idempotency_key: Option<String>,
    /// Reference to the uploaded input artifact, if any.
    pub input_url: Option<String>,
}

impl NewBulkJob {
    /// An **export** job in `format` with the given filter params and actor.
    #[must_use]
    pub fn export(format: BulkFormat, params: serde_json::Value, actor: Option<String>) -> Self {
        Self {
            kind: BulkKind::Export,
            format,
            params,
            actor,
            idempotency_key: None,
            input_url: None,
        }
    }

    /// Attach a client-supplied idempotency key (SEC-B9), trimmed; a blank
    /// key is treated as absent.
    #[must_use]
    pub fn with_idempotency_key(mut self, key: Option<String>) -> Self {
        self.idempotency_key = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
        self
    }
}

/// Insert a new `queued` bulk job and return its persisted row.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the insert fails.
pub async fn create(db: &PgPool, job: NewBulkJob) -> Result<Model> {
    let now = OffsetDateTime::now_utc();
    let expires_at = now + time::Duration::seconds(crate::bulk::BULK_ARTIFACT_TTL_SECS);
    let row = sqlx::query_as!(
        BulkJobRaw,
        "INSERT INTO bulk_jobs
             (id, kind, entity, format, status, params, rows_total, rows_processed,
              rows_created, rows_upserted, rows_to_review, rows_errored, actor,
              idempotency_key, input_url, result_url, error_report_url, created_at,
              updated_at, expires_at, artifact_deleted_at)
         VALUES ($1, $2, $3, $4, $5, $6, NULL, 0, 0, 0, 0, 0, $7, $8, $9, NULL, NULL, $10,
                 $10, $11, NULL)
         RETURNING id, kind, entity, format, status, params, rows_total, rows_processed,
                rows_created, rows_upserted, rows_to_review, rows_errored, actor,
                idempotency_key, input_url, result_url, error_report_url, created_at,
                updated_at, expires_at, artifact_deleted_at",
        Uuid::new_v4(),
        job.kind.as_str(),
        crate::streaming::ENTITY,
        job.format.as_str(),
        JobStatus::Queued.as_str(),
        job.params,
        job.actor,
        job.idempotency_key,
        job.input_url,
        offset_to_ts(now),
        offset_to_ts(expires_at),
    )
    .fetch_one(db)
    .await?;
    Ok(row.into())
}

/// Load one bulk job by id, or `None` if absent.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn find_by_id(db: &PgPool, id: Uuid) -> Result<Option<Model>> {
    let row = sqlx::query_as!(
        BulkJobRaw,
        "SELECT id, kind, entity, format, status, params, rows_total, rows_processed,
                rows_created, rows_upserted, rows_to_review, rows_errored, actor,
                idempotency_key, input_url, result_url, error_report_url, created_at,
                updated_at, expires_at, artifact_deleted_at
         FROM bulk_jobs
         WHERE id = $1
         LIMIT 1",
        id,
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(Into::into))
}

/// Find an existing job for this entity + `kind` bearing `idempotency_key` (SEC-B9).
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn find_by_idempotency_key(
    db: &PgPool,
    kind: BulkKind,
    key: &str,
) -> Result<Option<Model>> {
    let row = sqlx::query_as!(
        BulkJobRaw,
        "SELECT id, kind, entity, format, status, params, rows_total, rows_processed,
                rows_created, rows_upserted, rows_to_review, rows_errored, actor,
                idempotency_key, input_url, result_url, error_report_url, created_at,
                updated_at, expires_at, artifact_deleted_at
         FROM bulk_jobs
         WHERE entity = $1 AND kind = $2 AND idempotency_key = $3
         LIMIT 1",
        crate::streaming::ENTITY,
        kind.as_str(),
        key,
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(Into::into))
}

/// Create a job **idempotently** (SEC-B9).
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query/insert fails for a reason
/// other than a losing idempotency race.
pub async fn create_or_get_idempotent(db: &PgPool, job: NewBulkJob) -> Result<(Model, bool)> {
    if let Some(key) = job.idempotency_key.clone() {
        if let Some(existing) = find_by_idempotency_key(db, job.kind, &key).await? {
            return Ok((existing, true));
        }
        let kind = job.kind;
        return match create(db, job).await {
            Ok(model) => Ok((model, false)),
            Err(insert_err) => {
                if let Some(existing) = find_by_idempotency_key(db, kind, &key).await? {
                    Ok((existing, true))
                } else {
                    Err(insert_err)
                }
            }
        };
    }
    Ok((create(db, job).await?, false))
}

/// List the most recent bulk jobs (newest first), capped at `limit`.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn list_recent(db: &PgPool, limit: u64) -> Result<Vec<Model>> {
    let rows = sqlx::query_as!(
        BulkJobRaw,
        "SELECT id, kind, entity, format, status, params, rows_total, rows_processed,
                rows_created, rows_upserted, rows_to_review, rows_errored, actor,
                idempotency_key, input_url, result_url, error_report_url, created_at,
                updated_at, expires_at, artifact_deleted_at
         FROM bulk_jobs
         ORDER BY created_at DESC
         LIMIT $1",
        to_i64(limit),
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Transition a job to a new status, stamping `updated_at`.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the update fails.
pub async fn set_status(db: &PgPool, id: Uuid, status: JobStatus) -> Result<()> {
    let done = sqlx::query!(
        "UPDATE bulk_jobs SET status = $2, updated_at = $3 WHERE id = $1",
        id,
        status.as_str(),
        now(),
    )
    .execute(db)
    .await?;
    found(id, done.rows_affected())
}

/// Record the outcome of an export run: `completed` status, row count,
/// and the output reference.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the update fails.
pub async fn finish_export(
    db: &PgPool,
    id: Uuid,
    rows_total: u64,
    result_url: String,
) -> Result<()> {
    let done = sqlx::query!(
        "UPDATE bulk_jobs
         SET status = $2, rows_total = $3, rows_processed = $3, result_url = $4,
             updated_at = $5
         WHERE id = $1",
        id,
        JobStatus::Completed.as_str(),
        i64_of(rows_total),
        result_url,
        now(),
    )
    .execute(db)
    .await?;
    found(id, done.rows_affected())
}

/// Stamp `artifact_deleted_at = now` on a job once its stored artifacts have
/// been physically removed by [`crate::bulk::sweep`].
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the update fails.
pub async fn mark_artifact_deleted(db: &PgPool, id: Uuid) -> Result<()> {
    let now = now();
    let done = sqlx::query!(
        "UPDATE bulk_jobs SET artifact_deleted_at = $2, updated_at = $2 WHERE id = $1",
        id,
        now,
    )
    .execute(db)
    .await?;
    found(id, done.rows_affected())
}

/// Jobs eligible for physical artifact deletion: past `expires_at` and not yet
/// swept (`artifact_deleted_at IS NULL`), oldest deadline first.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn list_artifact_sweep_candidates(
    db: &PgPool,
    now: OffsetDateTime,
    limit: u64,
) -> Result<Vec<Model>> {
    let rows = sqlx::query_as!(
        BulkJobRaw,
        "SELECT id, kind, entity, format, status, params, rows_total, rows_processed,
                rows_created, rows_upserted, rows_to_review, rows_errored, actor,
                idempotency_key, input_url, result_url, error_report_url, created_at,
                updated_at, expires_at, artifact_deleted_at
         FROM bulk_jobs
         WHERE expires_at IS NOT NULL AND expires_at <= $1 AND artifact_deleted_at IS NULL
         ORDER BY expires_at ASC
         LIMIT $2",
        offset_to_ts(now),
        to_i64(limit),
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Move every lost job to `failed` when no live queue row for it remains and
/// either one failed or it has been stalled beyond `grace_minutes`.
///
/// # Errors
///
/// When the statement fails, including when `axa_queue` does not exist.
pub async fn mark_lost(db: &PgPool, worker: &str, grace_minutes: i32) -> Result<Vec<Uuid>> {
    let moved = sqlx::query_scalar!(
        "UPDATE bulk_jobs b
         SET status = 'failed', updated_at = now()
         WHERE b.status IN ('queued', 'running')
           AND NOT EXISTS (
               SELECT 1 FROM axa_queue q
               WHERE q.name = $1 AND q.args->>'job_id' = b.id::text AND q.status NOT IN ('failed', 'needs_review')
           )
           AND (
               EXISTS (
                   SELECT 1 FROM axa_queue q
                   WHERE q.name = $1 AND q.args->>'job_id' = b.id::text AND q.status IN ('failed', 'needs_review')
               )
               OR b.updated_at < $2
           )
         RETURNING b.id",
        worker,
        chrono::Utc::now() - chrono::Duration::minutes(i64::from(grace_minutes)),
    )
    .fetch_all(db)
    .await?;
    Ok(moved)
}

fn now() -> chrono::DateTime<chrono::Utc> {
    offset_to_ts(OffsetDateTime::now_utc())
}

fn found(id: Uuid, rows: u64) -> Result<()> {
    if rows == 0 {
        return Err(crate::Error::Internal(format!("bulk job {id} not found")));
    }
    Ok(())
}

fn i64_of(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}
