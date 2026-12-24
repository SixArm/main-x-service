//! `merge_records` model — record and query the record-merge history.

use axa::postgres_sqlx::Db;
use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::ModelResult;

/// One merge-history row: which duplicate folded into which survivor,
/// with a snapshot of the transferred payload. One row is written per
/// successful merge for auditability.
///
/// Serialized as-is by the merges endpoint, so the
/// field order and the `DateTime<FixedOffset>` timestamps are a fixed wire
/// shape.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    /// Row insert time (UTC) — when the merge happened.
    pub created_at: DateTime<FixedOffset>,
    /// Row last-modification time (UTC); only an erasure
    /// ([`Model::clear_transferred`]) ever changes a merge row.
    pub updated_at: DateTime<FixedOffset>,
    /// Auto-increment surrogate primary key; also the recency order key.
    pub id: i64,
    /// The surviving (main) pathway's `pid` — the record kept.
    pub main_pid: Uuid,
    /// The merged-away duplicate's `pid` — now soft-deleted.
    pub duplicate_pid: Uuid,
    /// Optional operator-supplied free-text reason for the merge.
    pub reason: Option<String>,
    /// The actor that performed the merge (bearer `sub`), else `None`.
    pub actor: Option<String>,
    /// JSON snapshot of the duplicate's payload at merge time, so the
    /// merged-away data is recoverable from the history. `None` once
    /// either record has been erased.
    pub transferred: Option<serde_json::Value>,
}

/// Recording and query helpers for the merge history.
impl Model {
    /// Record one merge. `transferred` is a snapshot of the merged-away
    /// duplicate's payload. `actor` is the caller's `sub` when a verified
    /// token was presented, else `None`.
    ///
    /// - `main_pid`: the surviving pathway (kept).
    /// - `duplicate_pid`: the merged-away pathway (now soft-deleted).
    /// - `reason`: optional operator-supplied free text.
    /// - `actor`: verified caller `sub`, or `None` when unauthenticated.
    /// - `transferred`: the duplicate's payload snapshot for recovery.
    ///
    /// Takes a [`Db`], so a merge writes its history row on its own
    /// transaction: neither can commit without the other.
    ///
    /// # Errors
    ///
    /// When the insert fails.
    pub async fn record(
        db: impl Into<Db<'_>>,
        main_pid: Uuid,
        duplicate_pid: Uuid,
        reason: Option<&str>,
        actor: Option<&str>,
        transferred: Option<serde_json::Value>,
    ) -> ModelResult<Self> {
        let mut conn = db.into().acquire().await?;
        // `id`, `created_at` and `updated_at` are column defaults.
        let row = sqlx::query_as!(
            Self,
            r#"INSERT INTO merge_records (main_pid, duplicate_pid, reason, actor, transferred)
               VALUES ($1, $2, $3, $4, $5)
               RETURNING created_at AS "created_at: _", updated_at AS "updated_at: _",
                         id, main_pid, duplicate_pid, reason, actor, transferred"#,
            main_pid,
            duplicate_pid,
            reason,
            actor,
            transferred,
        )
        .fetch_one(&mut *conn)
        .await?;
        Ok(row)
    }

    /// GDPR Art. 17: destroy the payload snapshot of every merge that
    /// names `pid`, as survivor or as duplicate, returning how many were
    /// destroyed. The row itself stays: that the merge happened, when and
    /// by whom. Nothing computes a digest over this table.
    ///
    /// Takes a connection because it belongs in the erasure's own
    /// transaction ([`crate::compliance::erasure`]).
    ///
    /// # Errors
    ///
    /// When the update fails.
    pub async fn clear_transferred(conn: &mut PgConnection, pid: Uuid) -> ModelResult<u64> {
        let done = sqlx::query!(
            "UPDATE merge_records
             SET transferred = NULL, updated_at = CURRENT_TIMESTAMP
             WHERE (main_pid = $1 OR duplicate_pid = $1) AND transferred IS NOT NULL",
            pid,
        )
        .execute(conn)
        .await?;
        Ok(done.rows_affected())
    }

    /// GDPR Art. 17: every other record connected to `pid` by merges, in
    /// either direction and through any number of steps, that has not been
    /// erased. A merge copies one record's content into the other, so each
    /// of these may still hold what `pid` held.
    ///
    /// Erased is decided on the `erased` audit row every erasure commits
    /// with, not on the name, which a live record could also carry. A
    /// record with no row here holds nothing and is left out.
    ///
    /// # Errors
    ///
    /// When the query fails.
    pub async fn also_held_by(conn: &mut PgConnection, pid: Uuid) -> ModelResult<Vec<Uuid>> {
        let pids = sqlx::query_scalar!(
            r#"WITH RECURSIVE connected (pid) AS (
                   SELECT $1::uuid
                   UNION
                   SELECT CASE WHEN m.main_pid = c.pid THEN m.duplicate_pid
                               ELSE m.main_pid END
                   FROM merge_records m
                   JOIN connected c ON c.pid IN (m.main_pid, m.duplicate_pid)
               )
               SELECT p.pid
               FROM care_pathways p
               JOIN connected c ON c.pid = p.pid
               WHERE p.pid <> $1
                 AND NOT (p.deleted_at IS NOT NULL AND EXISTS (
                     SELECT 1 FROM audit_logs a
                     WHERE a.entity_pid = p.pid AND a.action = 'erased'))
               ORDER BY p.pid"#,
            pid,
        )
        .fetch_all(conn)
        .await?;
        Ok(pids)
    }

    /// Most-recent merge records, capped at `limit`.
    ///
    /// # Errors
    ///
    /// When the query fails.
    pub async fn recent(db: &PgPool, limit: u64) -> ModelResult<Vec<Self>> {
        let rows = sqlx::query_as!(
            Self,
            r#"SELECT created_at AS "created_at: _", updated_at AS "updated_at: _",
                      id, main_pid, duplicate_pid, reason, actor, transferred
               FROM merge_records
               ORDER BY id DESC
               LIMIT $1"#,
            i64::try_from(limit).unwrap_or(i64::MAX),
        )
        .fetch_all(db)
        .await?;
        Ok(rows)
    }
}
