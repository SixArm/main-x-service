//! Records merged away and their survivors (spec §10.8, AUD-M25).
//!
//! A redirect points straight at the newest survivor, so reading one is a
//! single lookup. Writing a redirect and storing an edge take one advisory
//! lock, exclusive and shared, so neither can miss the other.

use entity_ref::EntityRef;
use sqlx::PgConnection;

use super::ModelResult;

/// The advisory lock redirect writers and edge writers share.
const LOCK: &str = "link-graph:merge-redirects";

/// Wait until no edge writer holds the redirects, for this transaction.
///
/// # Errors
///
/// When the query fails.
pub async fn lock_for_merge(conn: &mut PgConnection) -> ModelResult<()> {
    sqlx::query!("SELECT pg_advisory_xact_lock(hashtext($1))", LOCK)
        .fetch_one(conn)
        .await?;
    Ok(())
}

/// Keep merges out until this transaction ends; edge writers do not block
/// each other.
///
/// # Errors
///
/// When the query fails.
pub async fn lock_for_edge(conn: &mut PgConnection) -> ModelResult<()> {
    sqlx::query!("SELECT pg_advisory_xact_lock_shared(hashtext($1))", LOCK)
        .fetch_one(conn)
        .await?;
    Ok(())
}

/// The record that now stands for `r`: its survivor, or `r` itself.
///
/// # Errors
///
/// When the query fails.
pub async fn resolve(conn: &mut PgConnection, r: EntityRef) -> ModelResult<EntityRef> {
    let to = sqlx::query_scalar!(
        "SELECT to_ref FROM merge_redirects WHERE from_ref = $1",
        r.to_string(),
    )
    .fetch_optional(conn)
    .await?;
    Ok(to.and_then(|to| to.parse().ok()).unwrap_or(r))
}

/// Record that `merged_from` was merged into `survivor`, moving earlier
/// redirects to `merged_from` along. A merge that would point a record at
/// itself is ignored.
///
/// # Errors
///
/// When a query fails.
pub async fn record(
    conn: &mut PgConnection,
    merged_from: EntityRef,
    survivor: EntityRef,
) -> ModelResult<()> {
    let survivor = resolve(conn, survivor).await?;
    if survivor == merged_from {
        tracing::warn!(%merged_from, "merge would redirect a record to itself; ignored");
        return Ok(());
    }
    sqlx::query!(
        "UPDATE merge_redirects SET to_ref = $2 WHERE to_ref = $1",
        merged_from.to_string(),
        survivor.to_string(),
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "INSERT INTO merge_redirects (from_ref, to_ref) VALUES ($1, $2)
         ON CONFLICT (from_ref) DO UPDATE SET to_ref = excluded.to_ref",
        merged_from.to_string(),
        survivor.to_string(),
    )
    .execute(conn)
    .await?;
    Ok(())
}
