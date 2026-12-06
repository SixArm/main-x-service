//! Reads over `care_pathway_search_changes`, the side table search catch-up
//! pages through (`tasks.md` AUD-G9). A trigger fills it.

use std::collections::HashMap;

use sqlx::PgPool;
use uuid::Uuid;

use super::ModelResult;

/// One changed care pathway, as [`changes_after`] returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchChangeRow {
    /// Public id of the care pathway.
    pub pid: Uuid,
    /// Id of the transaction that last wrote the row.
    pub change_xid: i64,
    /// Whether the record has been soft-deleted.
    pub is_deleted: bool,
}

/// The transaction ids bounding one catch-up pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchSnapshot {
    /// Every transaction below this id has finished, so no row stamped with
    /// one can appear later.
    pub xmin: i64,
    /// No row visible now is stamped with this id or above.
    pub xmax: i64,
}

/// Changes a replica has not applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchLagSnapshot {
    /// Rows after the cursor that the replica has not applied.
    pub pending_records: i64,
    /// Age of the oldest of them, in seconds.
    pub oldest_pending_seconds: Option<f64>,
}

/// Read the current [`SearchSnapshot`]. Take it before reading changes.
///
/// # Errors
///
/// When the query fails.
pub async fn snapshot(db: &PgPool) -> ModelResult<SearchSnapshot> {
    let row = sqlx::query_as!(
        SearchSnapshot,
        r#"SELECT pg_snapshot_xmin(pg_current_snapshot())::text::bigint AS "xmin!",
                  pg_snapshot_xmax(pg_current_snapshot())::text::bigint AS "xmax!""#,
    )
    .fetch_one(db)
    .await?;
    Ok(row)
}

/// Re-stamp changes carrying a transaction id this database has not reached:
/// a logical restore keeps the source cluster's ids, which would otherwise
/// sort beyond every pass. A row a statement can see has an id below that
/// statement's horizon unless it came from elsewhere. Returns how many.
///
/// # Errors
///
/// When the update fails.
pub async fn restamp_foreign(db: &PgPool) -> ModelResult<u64> {
    let done = sqlx::query!(
        "UPDATE care_pathway_search_changes
         SET change_xid = pg_current_xact_id()::text::bigint
         WHERE change_xid >= pg_snapshot_xmax(pg_current_snapshot())::text::bigint"
    )
    .execute(db)
    .await?;
    Ok(done.rows_affected())
}

/// Up to `limit` changes after the `(change_xid, pid)` pair `after` and below
/// transaction id `before_xid`, in that order.
///
/// # Errors
///
/// When the query fails.
pub async fn changes_after(
    db: &PgPool,
    after: (i64, Uuid),
    before_xid: i64,
    limit: u64,
) -> ModelResult<Vec<SearchChangeRow>> {
    let rows = sqlx::query_as!(
        SearchChangeRow,
        r#"SELECT o.pid, c.change_xid, (o.deleted_at IS NOT NULL) AS "is_deleted!"
           FROM care_pathway_search_changes c
           JOIN care_pathways o ON o.pid = c.care_pathway_pid
           WHERE (c.change_xid, c.care_pathway_pid) > ($1, $2) AND c.change_xid < $3
           ORDER BY c.change_xid, c.care_pathway_pid
           LIMIT $4"#,
        after.0,
        after.1,
        before_xid,
        i64::try_from(limit).unwrap_or(i64::MAX),
    )
    .fetch_all(db)
    .await?;
    Ok(rows)
}

/// Count the changes after the `(change_xid, pid)` pair `after`, leaving out
/// those `applied` (pid to `change_xid`) at their current version.
///
/// # Errors
///
/// When the query fails.
pub async fn lag<S: std::hash::BuildHasher>(
    db: &PgPool,
    after: (i64, Uuid),
    applied: &HashMap<Uuid, i64, S>,
) -> ModelResult<SearchLagSnapshot> {
    let (pids, versions): (Vec<Uuid>, Vec<i64>) = applied.iter().map(|(k, v)| (*k, *v)).unzip();
    let row = sqlx::query_as!(
        SearchLagSnapshot,
        r#"SELECT COUNT(*) AS "pending_records!",
                  EXTRACT(EPOCH FROM now() - MIN(c.changed_at))::float8
                      AS oldest_pending_seconds
           FROM care_pathway_search_changes c
           WHERE (c.change_xid, c.care_pathway_pid) > ($1, $2)
             AND NOT EXISTS (
                 SELECT 1 FROM unnest($3::uuid[], $4::bigint[]) AS a(pid, xid)
                 WHERE a.pid = c.care_pathway_pid AND a.xid = c.change_xid
             )"#,
        after.0,
        after.1,
        &pids,
        &versions,
    )
    .fetch_one(db)
    .await?;
    Ok(row)
}
