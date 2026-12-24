//! The statements of a GDPR Art. 17 erasure
//! ([`crate::compliance::erasure`], which orders them and says why).
//!
//! Each runs on the caller's connection, which the erase handler makes one
//! transaction, so the erasure commits or rolls back whole.

use sqlx::PgConnection;
use uuid::Uuid;

use super::models::{EntityLinkRaw, entity_links};
use crate::Result;

/// Whether `persons` holds `id`, and if so whether it is active and whether
/// it is live (not deleted), **locking the row** until the caller's
/// transaction ends.
///
/// An erasure calls this first. It then waits for any update in flight, so the
/// rows that update inserts are there to be deleted, and no later writer can
/// slip in before the commit (`tasks.md` AUD-C2).
///
/// # Errors
///
/// When the query fails.
pub async fn person_activity(conn: &mut PgConnection, id: Uuid) -> Result<Option<(bool, bool)>> {
    let row = sqlx::query!(
        r#"SELECT active, deleted_at IS NULL AS "live!" FROM persons WHERE id = $1 FOR UPDATE"#,
        id,
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(|r| (r.active, r.live)))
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
            // The merge links stay: they name record ids only, and they are
            // how a later erasure finds the other records of the merge.
            sqlx::query!(
                "DELETE FROM person_links
                 WHERE person_id = $1 AND link_type NOT IN ('replaces', 'replaced_by')",
                id
            )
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
/// which is `NOT NULL`, takes `gender`; `erased_at` marks the tombstone; and
/// the two digests and the MAC become `NULL`, since they cover the erased
/// content. The erasure stamps new ones over the finished tombstone
/// (AUD-C14).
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
           erased_at = NOW(),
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

/// Every other record connected to `id` by merges, at any distance and in
/// both directions, that is not itself erased. Each may hold data copied
/// from `id`. An erased record between two others is walked through.
///
/// # Errors
///
/// When the query fails.
pub async fn also_held_by(conn: &mut PgConnection, id: Uuid) -> Result<Vec<Uuid>> {
    let ids = sqlx::query_scalar!(
        "WITH RECURSIVE held(id) AS (
             SELECT $1::uuid
             UNION
             SELECT CASE WHEN l.person_id = h.id THEN l.other_person_id ELSE l.person_id END
             FROM held h
             JOIN person_links l ON l.person_id = h.id OR l.other_person_id = h.id
             WHERE l.link_type IN ('replaces', 'replaced_by')
         )
         SELECT p.id FROM held JOIN persons p ON p.id = held.id
         WHERE p.id <> $1 AND p.erased_at IS NULL
         ORDER BY p.id",
        id,
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(ids)
}

/// Clear `event_outbox` of the person `id`, returning how many rows were
/// changed or deleted. An unpublished event still ships, with `name` for the
/// person's name and without the free-text `role` of a link event; a
/// published one is deleted.
///
/// The unpublished rows go first. A row the relay publishes meanwhile is then
/// caught by the delete.
///
/// # Errors
///
/// When a statement fails.
pub async fn clear_outbox(conn: &mut PgConnection, id: Uuid, name: &str) -> Result<u64> {
    let blanked = sqlx::query!(
        "UPDATE event_outbox
         SET payload = jsonb_set(jsonb_set(payload, '{data,role}', 'null', false),
                                 '{name}', to_jsonb($2::text))
         WHERE entity_pid = $1 AND published_at IS NULL",
        id,
        name,
    )
    .execute(&mut *conn)
    .await?;
    let deleted = sqlx::query!(
        "DELETE FROM event_outbox WHERE entity_pid = $1 AND published_at IS NOT NULL",
        id,
    )
    .execute(&mut *conn)
    .await?;
    Ok(blanked.rows_affected() + deleted.rows_affected())
}

/// Drop what the review queue recorded about how the person `id` compares
/// with others. The pair, its score and its decision stay.
///
/// # Errors
///
/// When the update fails.
pub async fn clear_review_evidence(conn: &mut PgConnection, id: Uuid) -> Result<()> {
    sqlx::query!(
        "UPDATE review_queue SET score_breakdown = NULL, evidence = NULL
         WHERE (record_id_a = $1 OR record_id_b = $1)
           AND (score_breakdown IS NOT NULL OR evidence IS NOT NULL)",
        id,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Blank the free-text `role` of every cross-service link from `id`, live or
/// withdrawn, and return the links' ids, under which their audit rows are
/// filed.
///
/// # Errors
///
/// When the update fails.
pub async fn blank_link_roles(conn: &mut PgConnection, id: Uuid) -> Result<Vec<Uuid>> {
    let ids = sqlx::query_scalar!(
        "UPDATE entity_links SET role = NULL WHERE from_pid = $1 RETURNING id",
        id,
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(ids)
}

/// Withdraw every live cross-service link from `id` and blank its free-text
/// `role`, returning those withdrawn.
///
/// # Errors
///
/// When the update fails.
pub async fn withdraw_links(conn: &mut PgConnection, id: Uuid) -> Result<Vec<entity_links::Model>> {
    let rows = sqlx::query_as!(
        EntityLinkRaw,
        "UPDATE entity_links SET deleted_at = NOW(), role = NULL
         WHERE from_pid = $1 AND deleted_at IS NULL
         RETURNING id, from_pid, kind, to_ref, role, confidence, provenance,
                   valid_from, valid_to, created_at, deleted_at",
        id,
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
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
           AND p.erased_at IS NULL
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
           AND p.erased_at IS NULL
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
