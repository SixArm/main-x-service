//! The statements of a GDPR Art. 17 erasure
//! ([`crate::compliance::erasure`], which orders them and says why).
//!
//! Each runs on the caller's connection, which the erase handler makes one
//! transaction, so the erasure commits or rolls back whole.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::Result;

/// Whether `persons` holds `id`, and if so whether it is active, **locking
/// the row** until the caller's transaction ends.
///
/// An erasure calls this first. It then waits for any update in flight, so the
/// rows that update inserts are there to be deleted, and no later writer can
/// slip in before the commit (`tasks.md` AUD-C2).
///
/// # Errors
///
/// When the query fails.
pub async fn person_activity(conn: &mut PgConnection, id: Uuid) -> Result<Option<bool>> {
    let active = sqlx::query_scalar!("SELECT active FROM persons WHERE id = $1 FOR UPDATE", id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(active)
}

/// Delete every row of one person-owned child `table` (each keyed by
/// `person_id`), returning how many went. `table` is one of
/// [`crate::compliance::erasure`]'s child tables; each has its own literal
/// statement, so a table name never reaches SQL as text.
///
/// # Errors
///
/// When the delete fails, or `table` is not a person-owned child table.
pub async fn delete_child_rows(conn: &mut PgConnection, table: &str, id: Uuid) -> Result<u64> {
    let done = match table {
        "person_names" => {
            sqlx::query!("DELETE FROM person_names WHERE person_id = $1", id)
                .execute(&mut *conn)
                .await?
        }
        "person_identifiers" => {
            sqlx::query!("DELETE FROM person_identifiers WHERE person_id = $1", id)
                .execute(&mut *conn)
                .await?
        }
        "person_addresses" => {
            sqlx::query!("DELETE FROM person_addresses WHERE person_id = $1", id)
                .execute(&mut *conn)
                .await?
        }
        "person_contacts" => {
            sqlx::query!("DELETE FROM person_contacts WHERE person_id = $1", id)
                .execute(&mut *conn)
                .await?
        }
        "person_documents" => {
            sqlx::query!("DELETE FROM person_documents WHERE person_id = $1", id)
                .execute(&mut *conn)
                .await?
        }
        "person_photos" => {
            sqlx::query!("DELETE FROM person_photos WHERE person_id = $1", id)
                .execute(&mut *conn)
                .await?
        }
        "person_links" => {
            sqlx::query!("DELETE FROM person_links WHERE person_id = $1", id)
                .execute(&mut *conn)
                .await?
        }
        "person_match_scores" => {
            sqlx::query!("DELETE FROM person_match_scores WHERE person_id = $1", id)
                .execute(&mut *conn)
                .await?
        }
        other => {
            return Err(crate::Error::Internal(format!(
                "{other} is not a person-owned child table"
            )));
        }
    };
    Ok(done.rows_affected())
}

/// Delete a person's emergency contacts and, first, their telecom rows,
/// which hang off the contacts rather than the person. Returns
/// `(telecom rows, contact rows)` deleted.
///
/// # Errors
///
/// When a delete fails.
pub async fn delete_emergency_contacts(conn: &mut PgConnection, id: Uuid) -> Result<(u64, u64)> {
    let telecom = sqlx::query!(
        "DELETE FROM person_emergency_contact_telecom WHERE emergency_contact_id IN
             (SELECT id FROM person_emergency_contacts WHERE person_id = $1)",
        id,
    )
    .execute(&mut *conn)
    .await?;
    let contacts = sqlx::query!(
        "DELETE FROM person_emergency_contacts WHERE person_id = $1",
        id
    )
    .execute(&mut *conn)
    .await?;
    Ok((telecom.rows_affected(), contacts.rows_affected()))
}

/// Scrub the parent row's own personal fields and retire it: `gender`,
/// which is `NOT NULL`, takes `gender`; the two digests and the MAC
/// become `NULL` (PE-E1: the MAC is a keyed digest of the same erased
/// content, so it goes with them).
///
/// # Errors
///
/// When the update fails.
pub async fn scrub_person(
    conn: &mut PgConnection,
    id: Uuid,
    gender: &str,
    actor: Option<&str>,
) -> Result<()> {
    sqlx::query!(
        "UPDATE persons SET
           gender = $2, birth_date = NULL, tax_id = NULL,
           deceased = FALSE, deceased_datetime = NULL,
           marital_status = NULL, multiple_birth = NULL,
           managing_organization_id = NULL,
           created_by = NULL, updated_by = NULL,
           content_hash = NULL, content_hash_sha3 = NULL, content_mac = NULL,
           active = FALSE, deleted_at = NOW(), deleted_by = $3,
           updated_at = NOW()
         WHERE id = $1",
        id,
        gender,
        actor,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Write back one tombstone name, `family` with no given names, prefixes
/// or suffixes, flagged as the person's **primary** name.
///
/// Primary because assembling a stored row into a `Person` requires one
/// (PE-E3): with the column left at its default, `false`, an erased row
/// failed on every read that includes deleted rows with "Person has no
/// primary name".
///
/// # Errors
///
/// When the insert fails.
pub async fn insert_tombstone_name(conn: &mut PgConnection, id: Uuid, family: &str) -> Result<()> {
    sqlx::query!(
        "INSERT INTO person_names
             (id, person_id, use_type, family, given, prefix, suffix, is_primary)
         VALUES ($1, $2, NULL, $3, ARRAY[]::text[], ARRAY[]::text[], ARRAY[]::text[], TRUE)",
        Uuid::new_v4(),
        id,
        family,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Withdraw every live cross-service link from `id`, returning how many.
///
/// # Errors
///
/// When the update fails.
pub async fn withdraw_links(conn: &mut PgConnection, id: Uuid) -> Result<u64> {
    let done = sqlx::query!(
        "UPDATE entity_links SET deleted_at = NOW()
         WHERE from_pid = $1 AND deleted_at IS NULL",
        id,
    )
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected())
}

/// Each `find_*` below takes `only`: `None` selects candidates, and `Some`
/// asks whether that one record still matches the same predicate, which a
/// sweep does again under the row lock before erasing it.
///
/// Find inactive (non-soft-deleted) person ids whose `updated_at` predates `cutoff`,
/// excluding already-erased tombstones (`NW-13`).
///
/// # Errors
///
/// When the query fails.
pub async fn find_inactive_older_than(
    db: impl sqlx::PgExecutor<'_>,
    cutoff: chrono::DateTime<chrono::Utc>,
    limit: u64,
    only: Option<Uuid>,
) -> Result<Vec<Uuid>> {
    let ids = sqlx::query_scalar!(
        "SELECT p.id
         FROM persons p
         WHERE p.active = FALSE
           AND p.deleted_at IS NULL
           AND p.updated_at < $1
           AND ($3::uuid IS NULL OR p.id = $3)
         ORDER BY p.updated_at ASC
         LIMIT $2",
        cutoff,
        super::to_i64(limit),
        only,
    )
    .fetch_all(db)
    .await?;
    Ok(ids)
}

/// Find soft-deleted person ids whose `deleted_at` predates `cutoff`, skipping
/// records already scrubbed into an `(erased)` tombstone (`NW-13`).
///
/// # Errors
///
/// When the query fails.
pub async fn find_deleted_older_than(
    db: impl sqlx::PgExecutor<'_>,
    cutoff: chrono::DateTime<chrono::Utc>,
    limit: u64,
    only: Option<Uuid>,
) -> Result<Vec<Uuid>> {
    let ids = sqlx::query_scalar!(
        "SELECT p.id
         FROM persons p
         WHERE p.deleted_at IS NOT NULL
           AND p.deleted_at < $1
           AND NOT (
               p.active = FALSE
               AND p.gender = 'unknown'
               AND p.content_hash IS NULL
               AND EXISTS (
                   SELECT 1 FROM person_names n
                   WHERE n.person_id = p.id
                     AND n.family = '(erased)'
                     AND n.is_primary = TRUE
               )
           )
           AND ($3::uuid IS NULL OR p.id = $3)
         ORDER BY p.deleted_at ASC
         LIMIT $2",
        cutoff,
        super::to_i64(limit),
        only,
    )
    .fetch_all(db)
    .await?;
    Ok(ids)
}

/// Find deceased person ids whose death date (falling back to `updated_at`) predates
/// `cutoff`, skipping already-erased tombstones (`NW-13`).
///
/// # Errors
///
/// When the query fails.
pub async fn find_deceased_older_than(
    db: impl sqlx::PgExecutor<'_>,
    cutoff: chrono::DateTime<chrono::Utc>,
    limit: u64,
    only: Option<Uuid>,
) -> Result<Vec<Uuid>> {
    let ids = sqlx::query_scalar!(
        "SELECT p.id
         FROM persons p
         WHERE p.deceased = TRUE
           AND COALESCE(p.deceased_datetime, p.updated_at) < $1
           AND NOT (
               p.deleted_at IS NOT NULL
               AND p.active = FALSE
               AND p.gender = 'unknown'
               AND p.content_hash IS NULL
               AND EXISTS (
                   SELECT 1 FROM person_names n
                   WHERE n.person_id = p.id
                     AND n.family = '(erased)'
                     AND n.is_primary = TRUE
               )
           )
           AND ($3::uuid IS NULL OR p.id = $3)
         ORDER BY COALESCE(p.deceased_datetime, p.updated_at) ASC
         LIMIT $2",
        cutoff,
        super::to_i64(limit),
        only,
    )
    .fetch_all(db)
    .await?;
    Ok(ids)
}
