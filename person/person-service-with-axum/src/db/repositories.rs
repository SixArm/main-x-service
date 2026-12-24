//! Person persistence via the repository pattern.
//!
//! [`PersonRepository`] is the storage-agnostic trait the rest of the
//! service depends on; [`PgPersonRepository`] is the PostgreSQL
//! implementation. The implementation maps the rich domain `Person`
//! to/from the normalized child tables (names, identifiers, addresses,
//! contacts, links, documents, emergency contacts, photos), wraps
//! multi-table writes in a transaction, performs soft deletes, and — when
//! configured — publishes a [`PersonEvent`](crate::streaming::PersonEvent)
//! and writes an audit row for every mutation. [`AuditContext`] carries
//! who/where provenance into those audit rows.
//!
//! Every statement against the person tables is here, as a `query!` /
//! `query_as!` / `query_scalar!` literal, including the record-integrity
//! reads behind `/api/records/verify` and the `integrity_resign` task.
//!
//! ## Record digests (INT-V1)
//!
//! Each write stamps the record's digests **over the record as stored**,
//! read back inside the write's own transaction (`stamp_digests`), not
//! over the value the caller sent. The two differ: storage drops an
//! address's `use`, truncates a time of death to microseconds, and skips a
//! telecom entry it cannot tag, so a digest over the caller's value made
//! a fresh record fail `/api/records/verify`.

// SEC-G4: user text in a `LIKE` pattern is escaped so it matches literally.
use axa::cursor_pagination::escape_like;
use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};
use std::collections::HashMap;
use uuid::Uuid;

use super::models::{
    AddressRow, ContactRow, DocumentRow, EmergencyContactRow, EmergencyTelecomRow, IdentifierRow,
    LinkRow, NameRow, PersonRow,
};
use super::{not_updated, to_i64};
use crate::Result;
use crate::db::outbox::OutboxInsert;
use crate::models::{
    Address, ContactPoint, ContactPointSystem, DocumentType, EmergencyContact, HumanName,
    Identifier, IdentityDocument, Person, PersonLink,
};
use crate::streaming::{EventKind, EventTransport};

/// Serialize a fieldless enum to its canonical serde string tag (used for
/// the document/telecom/address enum columns).
fn enum_to_tag<T: serde::Serialize>(value: &T) -> Option<String> {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
}

/// Parse a stored string tag back into a fieldless enum, or `None` if it is
/// absent or unrecognized.
fn tag_to_enum<T: serde::de::DeserializeOwned>(tag: Option<&String>) -> Option<T> {
    let t = tag?;
    serde_json::from_value(serde_json::Value::String(t.clone())).ok()
}

/// A list position as the `INTEGER` column takes it.
fn position(i: usize) -> i32 {
    i32::try_from(i).unwrap_or(i32::MAX)
}

/// The `gender` column's value: the DB CHECK constraint enforces lowercase
/// (`male`/`female`/`other`/`unknown`); `Gender`'s serde
/// `rename_all = "lowercase"` produces the same shape.
fn gender_tag(person: &Person) -> String {
    format!("{:?}", person.gender).to_lowercase()
}

/// Insert the `persons` parent row for `person`, with `created_at` and
/// `updated_at` both the transaction's `CURRENT_TIMESTAMP` and no digests:
/// [`stamp_digests`] writes those once the child rows are in.
///
/// The transaction's time, not this process's clock, because the digest
/// stamp is an `UPDATE`, and the `update_patients_updated_at` trigger sets
/// `updated_at` to `CURRENT_TIMESTAMP` as it lands. Stamping `created_at`
/// from the same clock keeps the two equal on a fresh record, as they were.
async fn insert_person_row(
    conn: &mut PgConnection,
    person: &Person,
    created_by: Option<&str>,
) -> Result<()> {
    sqlx::query!(
        "INSERT INTO persons
             (id, active, gender, birth_date, tax_id, deceased, deceased_datetime,
              marital_status, multiple_birth, managing_organization_id, created_at, updated_at,
              created_by, updated_by, deleted_at, deleted_by, content_hash, content_hash_sha3,
              content_mac)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP,
                 $11, NULL, NULL, NULL, NULL, NULL, NULL)",
        person.id,
        person.active,
        gender_tag(person),
        person.birth_date,
        person.tax_id,
        person.deceased,
        person.deceased_datetime,
        person.marital_status,
        person.multiple_birth,
        person.managing_organization,
        created_by,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Insert one `person_names` row.
async fn insert_name(
    conn: &mut PgConnection,
    person_id: Uuid,
    name: &HumanName,
    is_primary: bool,
) -> Result<()> {
    sqlx::query!(
        "INSERT INTO person_names
             (id, person_id, use_type, family, given, prefix, suffix, is_primary, created_at,
              updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        Uuid::new_v4(),
        person_id,
        name.use_type.as_ref().and_then(enum_to_tag),
        name.family,
        &name.given,
        &name.prefix,
        &name.suffix,
        is_primary,
        Utc::now(),
        Utc::now(),
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Insert every child row of `person` on `conn`: the primary name
/// (flagged `is_primary = true`) and additional names, identifiers,
/// addresses and contacts (the first of each flagged primary by
/// position), links, documents, emergency contacts with their telecom
/// rows, and photos.
///
/// `NameUse` / `IdentifierUse` / `ContactPointSystem` / `ContactPointUse`
/// / `LinkType` go through [`enum_to_tag`] (their own
/// `#[serde(rename_all = "lowercase")]`). PERSON-CONTACT-CASE found that
/// these five once used `format!("{:?}")` (`PascalCase`: `"Old"`,
/// `"Phone"`, `"Replaces"`), which every one of these columns'
/// lowercase-only CHECK constraints rejects with a `500 DATABASE_ERROR`.
/// An address's `use` is not stored (`use_type` is written `NULL`).
async fn insert_children(conn: &mut PgConnection, person: &Person) -> Result<()> {
    insert_name(conn, person.id, &person.name, true).await?;
    for name in &person.additional_names {
        insert_name(conn, person.id, name, false).await?;
    }
    for id in &person.identifiers {
        sqlx::query!(
            "INSERT INTO person_identifiers
                 (id, person_id, use_type, identifier_type, system, value, assigner, created_at,
                  updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            Uuid::new_v4(),
            person.id,
            id.use_type.as_ref().and_then(enum_to_tag),
            // `IdentifierType`'s `#[serde(rename_all = "UPPERCASE")]`
            // matches every named variant (`MRN`, `SSN`, …) and `Other`
            // (`OTHER`), which the CHECK constraint wants.
            enum_to_tag(&id.identifier_type).unwrap_or_default(),
            id.system,
            id.value,
            id.assigner,
            Utc::now(),
            Utc::now(),
        )
        .execute(&mut *conn)
        .await?;
    }
    for (idx, addr) in person.addresses.iter().enumerate() {
        sqlx::query!(
            "INSERT INTO person_addresses
                 (id, person_id, use_type, line1, line2, city, state, postal_code, country,
                  is_primary, created_at, updated_at)
             VALUES ($1, $2, NULL, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
            Uuid::new_v4(),
            person.id,
            addr.line1,
            addr.line2,
            addr.city,
            addr.state,
            addr.postal_code,
            addr.country,
            idx == 0,
            Utc::now(),
            Utc::now(),
        )
        .execute(&mut *conn)
        .await?;
    }
    for (idx, cp) in person.telecom.iter().enumerate() {
        sqlx::query!(
            "INSERT INTO person_contacts
                 (id, person_id, system, value, use_type, is_primary, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            Uuid::new_v4(),
            person.id,
            enum_to_tag(&cp.system).unwrap_or_default(),
            cp.value,
            cp.use_type.as_ref().and_then(enum_to_tag),
            idx == 0,
            Utc::now(),
            Utc::now(),
        )
        .execute(&mut *conn)
        .await?;
    }
    for link in &person.links {
        sqlx::query!(
            "INSERT INTO person_links
                 (id, person_id, other_person_id, link_type, created_at, created_by)
             VALUES ($1, $2, $3, $4, $5, NULL)",
            Uuid::new_v4(),
            person.id,
            link.other_person_id,
            // `LinkType`'s `#[serde(rename_all = "lowercase")]` matches the
            // CHECK constraint for `Replaces`/`Refer`/`Seealso`;
            // `ReplacedBy` carries its own `#[serde(rename = "replaced_by")]`
            // (PRO-P2, 2026-08-29).
            enum_to_tag(&link.link_type).unwrap_or_default(),
            Utc::now(),
        )
        .execute(&mut *conn)
        .await?;
    }
    insert_extra_collections(conn, person).await
}

/// Insert the normalized document / emergency-contact (+ telecom) / photo
/// child rows for `person` on connection `conn`.
async fn insert_extra_collections(conn: &mut PgConnection, person: &Person) -> Result<()> {
    for (i, doc) in person.documents.iter().enumerate() {
        sqlx::query!(
            "INSERT INTO person_documents
                 (id, person_id, document_type, number, issuing_country, issuing_authority,
                  issue_date, expiry_date, verified, position)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
            Uuid::new_v4(),
            person.id,
            enum_to_tag(&doc.document_type).unwrap_or_default(),
            doc.number,
            doc.issuing_country,
            doc.issuing_authority,
            doc.issue_date,
            doc.expiry_date,
            doc.verified,
            position(i),
        )
        .execute(&mut *conn)
        .await?;
    }
    for (i, ec) in person.emergency_contacts.iter().enumerate() {
        let ec_id = Uuid::new_v4();
        let addr = ec.address.as_ref();
        sqlx::query!(
            "INSERT INTO person_emergency_contacts
                 (id, person_id, name, relationship, is_primary, address_use_type,
                  address_line1, address_line2, address_city, address_state,
                  address_postal_code, address_country, position)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
            ec_id,
            person.id,
            ec.name,
            ec.relationship,
            ec.is_primary,
            addr.and_then(|a| a.use_type.as_ref().and_then(enum_to_tag)),
            addr.and_then(|a| a.line1.clone()),
            addr.and_then(|a| a.line2.clone()),
            addr.and_then(|a| a.city.clone()),
            addr.and_then(|a| a.state.clone()),
            addr.and_then(|a| a.postal_code.clone()),
            addr.and_then(|a| a.country.clone()),
            position(i),
        )
        .execute(&mut *conn)
        .await?;
        for (j, cp) in ec.telecom.iter().enumerate() {
            sqlx::query!(
                "INSERT INTO person_emergency_contact_telecom
                     (id, emergency_contact_id, system, value, use_type, position)
                 VALUES ($1, $2, $3, $4, $5, $6)",
                Uuid::new_v4(),
                ec_id,
                enum_to_tag(&cp.system).unwrap_or_default(),
                cp.value,
                cp.use_type.as_ref().and_then(enum_to_tag),
                position(j),
            )
            .execute(&mut *conn)
            .await?;
        }
    }
    for (i, url) in person.photo.iter().enumerate() {
        sqlx::query!(
            "INSERT INTO person_photos (id, person_id, url, position) VALUES ($1, $2, $3, $4)",
            Uuid::new_v4(),
            person.id,
            url,
            position(i),
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Delete every child row of person `id` on `conn`. Deleting the
/// emergency contacts cascades to their telecom rows.
async fn delete_children(conn: &mut PgConnection, id: Uuid) -> Result<()> {
    sqlx::query!("DELETE FROM person_names WHERE person_id = $1", id)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM person_identifiers WHERE person_id = $1", id)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM person_addresses WHERE person_id = $1", id)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM person_contacts WHERE person_id = $1", id)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM person_links WHERE person_id = $1", id)
        .execute(&mut *conn)
        .await?;
    sqlx::query!(
        "DELETE FROM person_emergency_contacts WHERE person_id = $1",
        id
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!("DELETE FROM person_documents WHERE person_id = $1", id)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM person_photos WHERE person_id = $1", id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Apply a person's parent-row update and wholesale child-row replacement
/// on `conn`, then stamp its digests over the record as stored. Shared by
/// [`PersonRepository::update`] and [`PersonRepository::merge`]: preserves
/// `created_*`, stamps `updated_at` to now and `updated_by` to `ctx`'s
/// actor, deletes every child row for the person, then re-inserts them
/// from the domain model. Runs on the caller's transaction so it shares
/// that commit boundary.
///
/// An id that matches no live row is an error: a soft-deleted or erased
/// record takes no further writes, so an update or merge that was in flight
/// cannot put personal data back onto a tombstone (`tasks.md` AUD-C2).
async fn apply_update_rows(
    conn: &mut PgConnection,
    person: &Person,
    ctx: &AuditContext,
) -> Result<()> {
    let done = sqlx::query!(
        "UPDATE persons
         SET active = $2, gender = $3, birth_date = $4, tax_id = $5, deceased = $6,
             deceased_datetime = $7, marital_status = $8, multiple_birth = $9,
             managing_organization_id = $10, updated_at = $11, updated_by = $12
         WHERE id = $1 AND deleted_at IS NULL",
        person.id,
        person.active,
        gender_tag(person),
        person.birth_date,
        person.tax_id,
        person.deceased,
        person.deceased_datetime,
        person.marital_status,
        person.multiple_birth,
        person.managing_organization,
        Utc::now(),
        // SEC-B8: the real caller when one is known.
        ctx.user_id,
    )
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(not_updated());
    }

    delete_children(conn, person.id).await?;
    insert_children(conn, person).await?;
    stamp_digests(conn, person.id).await
}

/// Write every digest of person `id` over the record **as stored**, read
/// back on `conn` inside the write's transaction (INT-V1), with the row's
/// own soft-delete stamp bound in.
///
/// The digest leaves out `created_at` and `updated_at`
/// ([`crate::compliance::record_integrity`]), so the `updated_at` the
/// trigger writes as this `UPDATE` lands cannot disturb it.
///
/// # Errors
///
/// When the record cannot be read back or serialized, or the update fails.
pub(crate) async fn stamp_digests(conn: &mut PgConnection, id: Uuid) -> Result<()> {
    let row = fetch_person_row(conn, id, true).await?.ok_or_else(|| {
        crate::Error::Validation("person not found while stamping digests".into())
    })?;
    let deleted_at = row.deleted_at.map(|d| d.timestamp_micros());
    let stored = assemble(conn, row).await?;
    let d = crate::compliance::record_integrity::digests_with_deleted_at(&stored, deleted_at)?;
    sqlx::query!(
        "UPDATE persons SET content_hash = $2, content_hash_sha3 = $3, content_mac = $4
         WHERE id = $1",
        id,
        d.sha256,
        d.sha3,
        d.mac,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Soft-delete the person `id` on `conn` by stamping `deleted_at` /
/// `deleted_by` (from `ctx`'s actor), leaving every other column (and the
/// child rows) in place, then restamping every digest over the row as now
/// stored. Factored from [`PersonRepository::delete`]'s soft-delete so
/// [`PersonRepository::merge`] can reuse it on its own transaction.
///
/// PE-D1: `deleted_at` is part of the record's pre-image, so a soft
/// delete changes all three digests. It used to rewrite only
/// `content_hash`, from the caller's pre-loaded copy, leaving
/// `content_hash_sha3` and `content_mac` describing the live record.
/// [`stamp_digests`] now writes all three over the stored row, on `conn`,
/// so a caller passing its transaction gets them in the same write.
///
/// An id that matches no **live** row is [`crate::Error::PersonNotFound`]: a
/// second delete must not replace who deleted the record and when, nor
/// restamp an erased tombstone (UPD-3).
async fn apply_soft_delete_row(
    conn: &mut PgConnection,
    id: &Uuid,
    ctx: &AuditContext,
) -> Result<()> {
    let done = sqlx::query!(
        "UPDATE persons SET deleted_at = $2, deleted_by = $3
         WHERE id = $1 AND deleted_at IS NULL",
        id,
        Utc::now(),
        // SEC-B8: the real caller when one is known.
        ctx.user_id.clone().or_else(|| Some("system".to_string())),
    )
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(crate::Error::PersonNotFound(id.to_string()));
    }
    stamp_digests(conn, *id).await
}

/// Lock the `persons` rows `ids` on `conn` until its transaction ends, in id
/// order, so two callers locking one pair cannot deadlock. An id with no row
/// locks nothing. Read the records after this, not before: what was read
/// earlier may have been edited since (UPD-3).
async fn lock_person_rows(conn: &mut PgConnection, ids: &[Uuid]) -> Result<()> {
    let mut ids = ids.to_vec();
    ids.sort();
    for id in ids {
        sqlx::query_scalar!(
            "SELECT id FROM persons WHERE id = $1 LIMIT 1 FOR UPDATE",
            id
        )
        .fetch_optional(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Lock the live person `id` on `conn` and read it under the lock. A record
/// that is not live, or that a writer this waited for deleted or erased, is
/// [`crate::Error::PersonNotFound`].
pub(crate) async fn lock_live(conn: &mut PgConnection, id: Uuid) -> Result<Person> {
    lock_person_rows(conn, &[id]).await?;
    read_person(conn, id, false)
        .await?
        .ok_or_else(|| crate::Error::PersonNotFound(id.to_string()))
}

/// The JSON snapshot of `person` an audit row holds.
fn snapshot(person: &Person) -> Result<serde_json::Value> {
    serde_json::to_value(person)
        .map_err(|e| crate::Error::Validation(format!("failed to serialize person: {e}")))
}

/// Read one `persons` row; a soft-deleted row only when `include_deleted`.
async fn fetch_person_row(
    conn: &mut PgConnection,
    id: Uuid,
    include_deleted: bool,
) -> Result<Option<PersonRow>> {
    let row = sqlx::query_as!(
        PersonRow,
        "SELECT id, active, gender, birth_date, tax_id, deceased, deceased_datetime,
                marital_status, multiple_birth, managing_organization_id, created_at,
                updated_at, created_by, updated_by, deleted_at, deleted_by, content_hash,
                content_hash_sha3, content_mac
         FROM persons
         WHERE id = $1 AND ($2 OR deleted_at IS NULL)
         LIMIT 1",
        id,
        include_deleted,
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row)
}

/// Load every child row of `row` on `conn` and reassemble the domain
/// [`Person`].
async fn assemble(conn: &mut PgConnection, row: PersonRow) -> Result<Person> {
    let id = row.id;
    let names = sqlx::query_as!(
        NameRow,
        "SELECT id, person_id, use_type, family, given, prefix, suffix, is_primary
         FROM person_names WHERE person_id = $1",
        id,
    )
    .fetch_all(&mut *conn)
    .await?;
    let identifiers = sqlx::query_as!(
        IdentifierRow,
        "SELECT id, person_id, use_type, identifier_type, system, value, assigner
         FROM person_identifiers WHERE person_id = $1",
        id,
    )
    .fetch_all(&mut *conn)
    .await?;
    let addresses = sqlx::query_as!(
        AddressRow,
        "SELECT id, person_id, line1, line2, city, state, postal_code, country
         FROM person_addresses WHERE person_id = $1",
        id,
    )
    .fetch_all(&mut *conn)
    .await?;
    let contacts = sqlx::query_as!(
        ContactRow,
        "SELECT id, person_id, system, value, use_type
         FROM person_contacts WHERE person_id = $1",
        id,
    )
    .fetch_all(&mut *conn)
    .await?;
    let links = sqlx::query_as!(
        LinkRow,
        "SELECT id, person_id, other_person_id, link_type
         FROM person_links WHERE person_id = $1",
        id,
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut person = PgPersonRepository::from_db_models(
        row,
        &names,
        &identifiers,
        &addresses,
        &contacts,
        &links,
    )?;
    load_extra_collections(conn, &mut person).await?;
    Ok(person)
}

/// Read and assemble person `id` on `conn`; a soft-deleted one only when
/// `include_deleted`.
async fn read_person(
    conn: &mut PgConnection,
    id: Uuid,
    include_deleted: bool,
) -> Result<Option<Person>> {
    match fetch_person_row(conn, id, include_deleted).await? {
        Some(row) => Ok(Some(assemble(conn, row).await?)),
        None => Ok(None),
    }
}

/// Load the normalized document / emergency-contact / photo child rows
/// for `person.id` and populate them onto `person`.
async fn load_extra_collections(conn: &mut PgConnection, person: &mut Person) -> Result<()> {
    let id = person.id;

    let doc_rows = sqlx::query_as!(
        DocumentRow,
        "SELECT document_type, number, issuing_country, issuing_authority, issue_date,
                expiry_date, verified
         FROM person_documents WHERE person_id = $1 ORDER BY position ASC",
        id,
    )
    .fetch_all(&mut *conn)
    .await?;
    person.documents = doc_rows
        .into_iter()
        .map(|r| IdentityDocument {
            document_type: tag_to_enum(Some(&r.document_type)).unwrap_or(DocumentType::Other),
            number: r.number,
            issuing_country: r.issuing_country,
            issuing_authority: r.issuing_authority,
            issue_date: r.issue_date,
            expiry_date: r.expiry_date,
            verified: r.verified,
        })
        .collect();

    let ec_rows = sqlx::query_as!(
        EmergencyContactRow,
        "SELECT id, name, relationship, is_primary, address_use_type, address_line1,
                address_line2, address_city, address_state, address_postal_code,
                address_country
         FROM person_emergency_contacts WHERE person_id = $1 ORDER BY position ASC",
        id,
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut emergency_contacts = Vec::with_capacity(ec_rows.len());
    for ec in ec_rows {
        let tel_rows = sqlx::query_as!(
            EmergencyTelecomRow,
            "SELECT system, value, use_type
             FROM person_emergency_contact_telecom
             WHERE emergency_contact_id = $1 ORDER BY position ASC",
            ec.id,
        )
        .fetch_all(&mut *conn)
        .await?;
        let telecom = tel_rows
            .into_iter()
            .map(|t| ContactPoint {
                system: tag_to_enum(Some(&t.system)).unwrap_or(ContactPointSystem::Other),
                value: t.value,
                use_type: tag_to_enum(t.use_type.as_ref()),
            })
            .collect();
        let has_address = ec.address_use_type.is_some()
            || ec.address_line1.is_some()
            || ec.address_line2.is_some()
            || ec.address_city.is_some()
            || ec.address_state.is_some()
            || ec.address_postal_code.is_some()
            || ec.address_country.is_some();
        let address = has_address.then(|| Address {
            use_type: tag_to_enum(ec.address_use_type.as_ref()),
            line1: ec.address_line1,
            line2: ec.address_line2,
            city: ec.address_city,
            state: ec.address_state,
            postal_code: ec.address_postal_code,
            country: ec.address_country,
        });
        emergency_contacts.push(EmergencyContact {
            name: ec.name,
            relationship: ec.relationship,
            telecom,
            address,
            is_primary: ec.is_primary,
        });
    }
    person.emergency_contacts = emergency_contacts;

    let photos = sqlx::query_scalar!(
        "SELECT url FROM person_photos WHERE person_id = $1 ORDER BY position ASC",
        id,
    )
    .fetch_all(&mut *conn)
    .await?;
    person.photo = photos;

    Ok(())
}

/// Request provenance attached to audit-log writes.
///
/// Defaults to a `"system"` actor with no network metadata; handlers
/// populate it from the inbound HTTP request when available.
#[derive(Debug, Clone)]
pub struct AuditContext {
    /// Authenticated user id, or `None` for anonymous/system actions.
    pub user_id: Option<String>,
    /// Originating client IP address, if known.
    pub ip_address: Option<String>,
    /// Originating `User-Agent` header, if known.
    pub user_agent: Option<String>,
}

impl Default for AuditContext {
    /// A `"system"` actor with no IP or user-agent.
    fn default() -> Self {
        Self {
            user_id: Some("system".to_string()),
            ip_address: None,
            user_agent: None,
        }
    }
}

/// The side effect of a create or update made on a caller's
/// transaction ([`PersonRepository::create_on`] /
/// [`PersonRepository::update_on`]): the in-memory event. Run it with
/// [`PersonRepository::after_commit`] once that transaction has
/// committed; dropping this on a rollback is correct, since an event for a
/// write that never landed would describe a record that does not exist.
#[must_use = "run it with `after_commit` once the transaction has committed"]
pub struct AfterCommit {
    /// The event to publish.
    event: crate::streaming::PersonEvent,
}

/// The three records of a merge, as [`PersonRepository::merge_on`] writes it.
#[derive(Debug, Clone, Copy)]
pub struct MergeWrite<'a> {
    /// The survivor as [`PersonRepository::lock_for_merge`] read it.
    pub survivor: &'a Person,
    /// The duplicate as [`PersonRepository::lock_for_merge`] read it.
    pub duplicate: &'a Person,
    /// The survivor with the duplicate folded in.
    pub merged: &'a Person,
}

/// Storage-agnostic CRUD + search interface for [`Person`] records.
///
/// `Send + Sync` so it can be shared as `Arc<dyn PersonRepository>`
/// across async handlers.
#[async_trait::async_trait]
pub trait PersonRepository: Send + Sync {
    /// Persist a new person (and its child rows) and return the stored
    /// form. `ctx` is the acting caller (SEC-B8): it is stamped onto the
    /// row's `created_by` and carried into the `CREATE` audit row, instead
    /// of the previously-hard-coded `"system"` actor.
    async fn create(&self, person: &Person, ctx: &AuditContext) -> Result<Person>;

    /// Fetch a non-deleted person by id, or `None` if absent/soft-deleted.
    async fn get_by_id(&self, id: &Uuid) -> Result<Option<Person>>;

    /// [`Self::get_by_id`] on the caller's connection `conn`, so a caller
    /// holding a transaction (and a lock on it) reads without taking a
    /// second pooled connection.
    async fn get_by_id_on(&self, conn: &mut PgConnection, id: &Uuid) -> Result<Option<Person>>;

    /// [`Self::create`]'s writes on the caller's open transaction `conn`:
    /// the rows, the digests, (under the outbox transport) the outbox row
    /// and the audit row. Returns the stored form and the [`AfterCommit`]
    /// event, which the caller publishes once it has committed. This is what lets a
    /// caller hold a lock across the write: the bulk import takes its
    /// stable-key advisory lock (SEC-B3) on `conn` and writes on it too, so
    /// one pooled connection is enough (PE-B1).
    async fn create_on(
        &self,
        conn: &mut PgConnection,
        person: &Person,
        ctx: &AuditContext,
    ) -> Result<(Person, AfterCommit)>;

    /// [`Self::update`]'s writes on the caller's open transaction `conn`,
    /// as [`Self::create_on`]. Takes the row lock itself, and a record that
    /// is not live under it is [`crate::Error::PersonNotFound`].
    async fn update_on(
        &self,
        conn: &mut PgConnection,
        person: &Person,
        ctx: &AuditContext,
    ) -> Result<(Person, AfterCommit)>;

    /// Publish the event of a [`Self::create_on`] / [`Self::update_on`]
    /// whose transaction has committed.
    async fn after_commit(&self, after: AfterCommit);

    /// Replace a person and all its child rows, returning the new state.
    /// `ctx` is the acting caller (SEC-B8): stamped onto `updated_by` and
    /// carried into the `UPDATE` audit row. A record that is not live is
    /// [`crate::Error::PersonNotFound`], and nothing is written.
    async fn update(&self, person: &Person, ctx: &AuditContext) -> Result<Person>;

    /// Lock both records of a merge on the caller's open transaction
    /// `conn`, in id order, and return `(survivor, duplicate)` as they stand
    /// under the lock, `None` for one that is not live. The caller decides
    /// on and folds what this returns, and nothing it read earlier, so an
    /// edit committed in between is neither lost nor undecided (UPD-3).
    async fn lock_for_merge(
        &self,
        conn: &mut PgConnection,
        survivor_id: &Uuid,
        duplicate_id: &Uuid,
    ) -> Result<(Option<Person>, Option<Person>)>;

    /// Write a merge on the caller's open transaction `conn`, which holds
    /// the locks [`Self::lock_for_merge`] took: the merged survivor's
    /// parent and child rows, the duplicate's soft delete, the merge links
    /// between the two (`Replaces` comes in `merged`, `ReplacedBy` is added
    /// to the duplicate) and both audit rows, so the whole merge commits or
    /// rolls back at once. Under the outbox transport a `Merged` outbox row
    /// for the survivor (carrying the duplicate's pid via `merged_from`) and
    /// a `Deleted` one for the duplicate go with it. Returns the survivor as
    /// stored; call [`Self::merge_committed`] after the commit. `ctx` is the
    /// acting caller (SEC-B8): the one operator who initiated the merge,
    /// stamped onto both the survivor's `updated_by` and the duplicate's
    /// `deleted_by`, and carried into both the `UPDATE` and `DELETE`
    /// audit rows.
    async fn merge_on(
        &self,
        conn: &mut PgConnection,
        merge: MergeWrite<'_>,
        ctx: &AuditContext,
    ) -> Result<Person>;

    /// Publish the in-memory `Merged` and `Deleted` events of a
    /// [`Self::merge_on`] whose transaction has committed.
    fn merge_committed(&self, survivor_id: Uuid, duplicate_id: Uuid);

    /// Soft-delete a person (sets `deleted_at`; row is retained). `ctx` is
    /// the acting caller (SEC-B8): stamped onto `deleted_by` and carried
    /// into the `DELETE` audit row. A record that is not live is
    /// [`crate::Error::PersonNotFound`], and nothing is written.
    async fn delete(&self, id: &Uuid, ctx: &AuditContext) -> Result<()>;

    /// Find persons whose family name matches `query` (case-insensitive).
    async fn search(&self, query: &str) -> Result<Vec<Person>>;

    /// Ids of persons not deleted whose family name is `family` and who share
    /// the birth date or the first given name, ignoring case. Those with the
    /// birth date come first, `limit` at most.
    async fn ids_sharing_name(
        &self,
        family: &str,
        given: Option<&str>,
        birth_date: Option<chrono::NaiveDate>,
        limit: i64,
    ) -> Result<Vec<Uuid>>;

    /// Ids of persons not deleted holding any of `keys` as a tax ID, an
    /// identifier value or a document number, `limit` at most. A key is
    /// lower case with only ASCII letters and digits.
    ///
    /// # Errors
    ///
    /// Returns an error if the query fails.
    async fn ids_sharing_identifier(&self, keys: &[String], limit: i64) -> Result<Vec<Uuid>>;

    /// Page through active, non-deleted persons via `limit`/`offset`.
    async fn list_active(&self, limit: u64, offset: u64) -> Result<Vec<Person>>;

    /// Up to `limit` active persons in id order, from after the id
    /// `after`: the batch scan's walk. A position by id, unlike an offset,
    /// holds when rows are deleted or merged (AUD-M22).
    async fn list_active_after(&self, after: Option<Uuid>, limit: u64) -> Result<Vec<Person>>;

    /// Whether the row `id` exists, soft-deleted or not.
    async fn row_exists(&self, id: &Uuid) -> Result<bool>;
}

/// `PostgreSQL` [`PersonRepository`] backed by sqlx.
///
/// Optionally fans out to an event publisher and audit log; both are set
/// via the `with_*` builder methods and are no-ops when absent.
pub struct PgPersonRepository {
    /// The connection pool (cheap to clone).
    db: PgPool,
    /// Optional sink for [`PersonEvent`](crate::streaming::PersonEvent)s.
    event_publisher: Option<std::sync::Arc<dyn crate::streaming::EventProducer>>,
    /// Optional audit-trail writer.
    audit_log: Option<std::sync::Arc<super::audit::AuditLogRepository>>,
    /// Which event transport is active (durable event bus, Phase 2).
    /// [`EventTransport::Memory`] (default) keeps the legacy post-commit
    /// in-memory publish; [`EventTransport::Outbox`] additionally writes
    /// one `event_outbox` row **inside** each write's transaction.
    transport: EventTransport,
}

impl PgPersonRepository {
    /// Build a repository over `db` with no event/audit sinks attached and
    /// the default [`EventTransport::Memory`] transport (behaviour
    /// unchanged from before the outbox landed).
    #[must_use]
    pub fn new(db: PgPool) -> Self {
        Self {
            db,
            event_publisher: None,
            audit_log: None,
            transport: EventTransport::Memory,
        }
    }

    /// Builder: select the event transport (see [`EventTransport`]).
    /// `AppState` wires this from `PERSON_EVENT_TRANSPORT` via
    /// [`crate::streaming::transport`].
    #[must_use]
    pub fn with_transport(mut self, transport: EventTransport) -> Self {
        self.transport = transport;
        self
    }

    /// Move the duplicate's cross-service edges to the survivor (AUD-M24),
    /// auditing each and, under the outbox transport, enqueueing `linked`
    /// for a moved edge and `unlinked` for a withdrawn one. Called after
    /// the `merged` event is enqueued, so consumers see the merge first.
    async fn move_links(
        &self,
        conn: &mut sqlx::PgConnection,
        survivor: &Person,
        duplicate_id: &Uuid,
        ctx: &AuditContext,
    ) -> Result<()> {
        let (moved, withdrawn) =
            crate::db::entity_links::move_to_survivor(conn, *duplicate_id, survivor.id).await?;
        let moved = moved.into_iter().map(|link| (link, EventKind::Linked));
        let withdrawn = withdrawn
            .into_iter()
            .map(|link| (link, EventKind::Unlinked));
        for (link, kind) in moved.chain(withdrawn) {
            if self.transport.is_outbox() {
                crate::api::rest::links::enqueue_link_event(conn, survivor, &link, None, kind)
                    .await?;
            }
            if let Some(ref audit_log) = self.audit_log {
                let row = serde_json::to_value(&link).map_err(|e| {
                    crate::Error::Validation(format!("failed to serialize link: {e}"))
                })?;
                let was = serde_json::json!({ "from_pid": duplicate_id });
                audit_log
                    .log_update_on(&mut *conn, "person_link", link.id, was, row, ctx)
                    .await?;
            }
        }
        Ok(())
    }

    /// When the outbox transport is active, enqueue one `event_outbox`
    /// row for `kind` applied to `person` **on `conn`** — pass the open
    /// transaction so the row commits with the entity write (the outbox
    /// atomicity guarantee). A no-op under [`EventTransport::Memory`].
    async fn enqueue_outbox(
        &self,
        conn: &mut PgConnection,
        person: &Person,
        kind: EventKind,
    ) -> Result<()> {
        if self.transport.is_outbox() {
            OutboxInsert::for_event(person, kind)?
                .insert_on(conn)
                .await?;
        }
        Ok(())
    }

    /// Attach an event publisher; returns `self` for chaining.
    #[must_use]
    pub fn with_event_publisher(
        mut self,
        publisher: std::sync::Arc<dyn crate::streaming::EventProducer>,
    ) -> Self {
        self.event_publisher = Some(publisher);
        self
    }

    /// Attach an audit-log repository; returns `self` for chaining.
    #[must_use]
    pub fn with_audit_log(
        mut self,
        audit_log: std::sync::Arc<super::audit::AuditLogRepository>,
    ) -> Self {
        self.audit_log = Some(audit_log);
        self
    }

    /// Publish `event` if a publisher is set; log and swallow any error.
    fn publish_event(&self, event: crate::streaming::PersonEvent) {
        // Every committed write comes here once, whichever API made it. A
        // merge announces its duplicate as `Deleted` too.
        match &event {
            crate::streaming::PersonEvent::Created { .. } => {
                crate::metrics::METRICS.person_created_total.inc();
            }
            crate::streaming::PersonEvent::Updated { .. } => {
                crate::metrics::METRICS.person_updated_total.inc();
            }
            crate::streaming::PersonEvent::Deleted { .. } => {
                crate::metrics::METRICS.person_deleted_total.inc();
            }
            _ => {}
        }
        if let Some(ref publisher) = self.event_publisher
            && let Err(e) = publisher.publish(event)
        {
            tracing::error!("Failed to publish event: {}", e);
        }
    }

    /// Rebuild a domain [`HumanName`] from a stored `person_names` row,
    /// parsing the stored lowercase `use_type` tag back to its
    /// [`NameUse`](crate::models::NameUse) variant via [`tag_to_enum`].
    fn human_name_from_db(n: &NameRow) -> HumanName {
        let use_type = tag_to_enum(n.use_type.as_ref());
        HumanName {
            use_type,
            family: n.family.clone(),
            given: n.given.clone(),
            prefix: n.prefix.clone(),
            suffix: n.suffix.clone(),
        }
    }

    /// Rebuild a domain [`Identifier`] from a stored `person_identifiers`
    /// row, parsing the stringified `identifier_type` / `use_type`.
    fn identifier_from_db(id: &IdentifierRow) -> Identifier {
        use crate::models::IdentifierType;
        // Falls back to `Other` for an unrecognized tag — covers both the
        // literal `'OTHER'` row and any forward-compatible unknown value.
        let identifier_type =
            tag_to_enum(Some(&id.identifier_type)).unwrap_or(IdentifierType::Other);
        let use_type = tag_to_enum(id.use_type.as_ref());
        Identifier {
            identifier_type,
            use_type,
            system: id.system.clone(),
            value: id.value.clone(),
            assigner: id.assigner.clone(),
        }
    }

    /// Reassemble a domain [`Person`] from its parent row and child rows.
    ///
    /// Parses stringified enums back to their domain variants (unknown
    /// values fall back to `Other`/`Unknown` or are dropped). Errors if no
    /// primary name is present. `documents`, `emergency_contacts` and
    /// `photo` come back empty and are loaded by `load_extra_collections`.
    fn from_db_models(
        db_person: PersonRow,
        db_names: &[NameRow],
        db_identifiers: &[IdentifierRow],
        db_addresses: &[AddressRow],
        db_contacts: &[ContactRow],
        db_links: &[LinkRow],
    ) -> Result<Person> {
        use crate::models::{ContactPointSystem, Gender, LinkType};

        // Parse gender. DB stores lowercase per CHECK constraint
        // ('male'/'female'/'other'/'unknown'); accept PascalCase too
        // so rows written by older code (when persisted via the
        // legacy `format!("{:?}", …)` path) still round-trip.
        let gender = match db_person.gender.to_lowercase().as_str() {
            "male" => Gender::Male,
            "female" => Gender::Female,
            "other" => Gender::Other,
            _ => Gender::Unknown,
        };

        // Get primary name
        let primary_name = db_names
            .iter()
            .find(|n| n.is_primary)
            .ok_or_else(|| crate::Error::Validation("Person has no primary name".to_string()))?;
        let name = Self::human_name_from_db(primary_name);

        // Additional names
        let additional_names = db_names
            .iter()
            .filter(|n| !n.is_primary)
            .map(Self::human_name_from_db)
            .collect();

        // Identifiers
        let identifiers = db_identifiers
            .iter()
            .map(Self::identifier_from_db)
            .collect();

        // Addresses
        let addresses = db_addresses
            .iter()
            .map(|addr| Address {
                use_type: None,
                line1: addr.line1.clone(),
                line2: addr.line2.clone(),
                city: addr.city.clone(),
                state: addr.state.clone(),
                postal_code: addr.postal_code.clone(),
                country: addr.country.clone(),
            })
            .collect();

        // Telecom
        let telecom = db_contacts
            .iter()
            .filter_map(|cp| {
                let system: ContactPointSystem = tag_to_enum(Some(&cp.system))?;
                let use_type = tag_to_enum(cp.use_type.as_ref());

                Some(ContactPoint {
                    system,
                    value: cp.value.clone(),
                    use_type,
                })
            })
            .collect();

        // Links. A row this crate itself wrote always has a recognized
        // tag; `filter_map` only guards against a hand-edited row.
        let links = db_links
            .iter()
            .filter_map(|link| {
                let link_type: LinkType = tag_to_enum(Some(&link.link_type))?;
                Some(PersonLink {
                    other_person_id: link.other_person_id,
                    link_type,
                })
            })
            .collect();

        Ok(Person {
            id: db_person.id,
            identifiers,
            active: db_person.active,
            name,
            additional_names,
            telecom,
            gender,
            birth_date: db_person.birth_date,
            deceased: db_person.deceased,
            deceased_datetime: db_person.deceased_datetime,
            addresses,
            marital_status: db_person.marital_status,
            multiple_birth: db_person.multiple_birth,
            tax_id: db_person.tax_id,
            // Loaded separately from child tables by `load_extra_collections`.
            documents: vec![],
            emergency_contacts: vec![],
            photo: vec![],
            managing_organization: db_person.managing_organization_id,
            links,
            created_at: db_person.created_at,
            updated_at: db_person.updated_at,
        })
    }
}

#[async_trait::async_trait]
impl PersonRepository for PgPersonRepository {
    /// Insert the person, all child rows and a CREATE audit row in one
    /// transaction, with digests stamped over the stored record, then
    /// publish a `Created` event ([`Self::create_on`], then
    /// [`Self::after_commit`]).
    async fn create(&self, person: &Person, ctx: &AuditContext) -> Result<Person> {
        let mut txn = self.db.begin().await?;
        let (result, after) = self.create_on(&mut txn, person, ctx).await?;
        txn.commit().await?;
        self.after_commit(after).await;
        Ok(result)
    }

    /// Load a person and its associations, skipping soft-deleted rows.
    async fn get_by_id(&self, id: &Uuid) -> Result<Option<Person>> {
        let mut conn = self.db.acquire().await?;
        read_person(&mut conn, *id, false).await
    }

    async fn get_by_id_on(&self, conn: &mut PgConnection, id: &Uuid) -> Result<Option<Person>> {
        read_person(conn, *id, false).await
    }

    async fn create_on(
        &self,
        conn: &mut PgConnection,
        person: &Person,
        ctx: &AuditContext,
    ) -> Result<(Person, AfterCommit)> {
        // SEC-B8: stamp the real caller when one is known.
        insert_person_row(conn, person, ctx.user_id.as_deref()).await?;
        insert_children(conn, person).await?;
        // Digests over the record as stored, in this transaction (INT-V1).
        stamp_digests(conn, person.id).await?;

        // Durable event bus (Phase 2): under the outbox transport, write
        // the `event_outbox` row **inside this same transaction**, before
        // the commit, so the entity rows and the event commit atomically
        // (or roll back together). A no-op under the memory transport,
        // which keeps the post-commit in-memory publish.
        self.enqueue_outbox(conn, person, EventKind::Created)
            .await?;

        let result = read_person(conn, person.id, true)
            .await?
            .ok_or_else(|| crate::Error::Validation("Person not found after create".to_string()))?;
        // In this transaction, so an erasure that waits for it redacts the
        // audit row too. A failed audit write rolls the create back.
        if let Some(ref audit_log) = self.audit_log {
            audit_log
                .log_create_on(&mut *conn, "Person", result.id, snapshot(&result)?, ctx)
                .await?;
        }
        let after = AfterCommit {
            event: crate::streaming::PersonEvent::Created {
                person: result.clone(),
                timestamp: Utc::now(),
            },
        };
        Ok((result, after))
    }

    /// Update the parent row, then delete-and-reinsert all child rows in
    /// one transaction (a simple full-replace) with an UPDATE audit row
    /// holding the before/after JSON, then publish an `Updated` event ([`Self::update_on`], then [`Self::after_commit`]).
    async fn update(&self, person: &Person, ctx: &AuditContext) -> Result<Person> {
        let mut txn = self.db.begin().await?;
        let (result, after) = self.update_on(&mut txn, person, ctx).await?;
        txn.commit().await?;
        self.after_commit(after).await;
        Ok(result)
    }

    async fn update_on(
        &self,
        conn: &mut PgConnection,
        person: &Person,
        ctx: &AuditContext,
    ) -> Result<(Person, AfterCommit)> {
        // The old values are read under the row lock, so an update that waits
        // for a delete or an erasure finds the record gone.
        let old_person = lock_live(conn, person.id).await?;

        // Parent-row update + wholesale child-row replacement + digest
        // stamp, shared with `merge` (see `apply_update_rows`).
        apply_update_rows(conn, person, ctx).await?;

        // Outbox row shares the update transaction (see `create_on`).
        self.enqueue_outbox(conn, person, EventKind::Updated)
            .await?;

        let result = read_person(conn, person.id, false)
            .await?
            .ok_or_else(|| crate::Error::Validation("Person not found after update".to_string()))?;
        // Under the row lock, as in `create_on`.
        if let Some(ref audit_log) = self.audit_log {
            audit_log
                .log_update_on(
                    &mut *conn,
                    "Person",
                    result.id,
                    snapshot(&old_person)?,
                    snapshot(&result)?,
                    ctx,
                )
                .await?;
        }
        let after = AfterCommit {
            event: crate::streaming::PersonEvent::Updated {
                person: result.clone(),
                timestamp: Utc::now(),
            },
        };
        Ok((result, after))
    }

    async fn after_commit(&self, after: AfterCommit) {
        self.publish_event(after.event);
    }

    async fn lock_for_merge(
        &self,
        conn: &mut PgConnection,
        survivor_id: &Uuid,
        duplicate_id: &Uuid,
    ) -> Result<(Option<Person>, Option<Person>)> {
        // SEC-B5: the lock also serialises two merges of one duplicate, so
        // the second finds it gone instead of folding it into another
        // survivor.
        lock_person_rows(conn, &[*survivor_id, *duplicate_id]).await?;
        let survivor = read_person(conn, *survivor_id, false).await?;
        let duplicate = read_person(conn, *duplicate_id, false).await?;
        Ok((survivor, duplicate))
    }

    async fn merge_on(
        &self,
        conn: &mut PgConnection,
        merge: MergeWrite<'_>,
        ctx: &AuditContext,
    ) -> Result<Person> {
        let MergeWrite {
            survivor,
            duplicate,
            merged,
        } = merge;
        // The duplicate's identifiers move to the survivor, and
        // `person_identifiers` is unique on `(system, value)` across the
        // table, so the duplicate's rows must go first: written with them
        // still in place, every merge of a duplicate holding an identifier
        // violated the key and answered `500`. Its pre-image, identifiers
        // and all, stays in the audit trail's DELETE row.
        sqlx::query!(
            "DELETE FROM person_identifiers WHERE person_id = $1",
            duplicate.id
        )
        .execute(&mut *conn)
        .await?;
        apply_update_rows(conn, merged, ctx).await?;

        // The survivor's `Replaces` link goes when an update leaves it out,
        // so the duplicate records the merge too. An erasure follows these
        // links to say which other records hold its data (UPD-4).
        sqlx::query!(
            "INSERT INTO person_links
                 (id, person_id, other_person_id, link_type, created_at, created_by)
             VALUES ($1, $2, $3, 'replaced_by', NOW(), NULL)
             ON CONFLICT DO NOTHING",
            Uuid::new_v4(),
            duplicate.id,
            merged.id,
        )
        .execute(&mut *conn)
        .await?;

        // Soft-delete the duplicate (shared with `delete`), restamping all
        // three digests over its stored row on this transaction (PE-D1),
        // so its tombstone does not read as tampered. The same `ctx`
        // applies to both halves of the merge — one operator initiated
        // the whole action.
        apply_soft_delete_row(conn, &duplicate.id, ctx).await?;

        // Durable event bus (Phase 2): a `Merged` outbox row for the
        // survivor (carrying the duplicate's pid via `merged_from`, so a
        // merge-repointing consumer can move edges off the duplicate) and a
        // `Deleted` outbox row for the duplicate — both inside this
        // transaction. A no-op under the memory transport.
        if self.transport.is_outbox() {
            OutboxInsert::for_merge(merged, &duplicate.id)?
                .insert_on(conn)
                .await?;
            OutboxInsert::for_event(duplicate, EventKind::Deleted)?
                .insert_on(conn)
                .await?;
        }

        self.move_links(conn, merged, &duplicate.id, ctx).await?;

        let stored = read_person(conn, merged.id, false)
            .await?
            .ok_or_else(|| crate::Error::Validation("Person not found after merge".to_string()))?;

        // SEC-B10: write the merge audit rows **inside** the transaction so
        // they commit atomically with the merge — a crash after commit can no
        // longer leave a durable merge with no audit trail. An audit-write
        // failure rolls the whole merge back. SEC-B8: both rows carry the
        // real acting operator (`ctx`).
        if let Some(ref audit_log) = self.audit_log {
            audit_log
                .log_update_on(
                    &mut *conn,
                    "Person",
                    stored.id,
                    snapshot(survivor)?,
                    snapshot(&stored)?,
                    ctx,
                )
                .await?;
            audit_log
                .log_delete_on(
                    &mut *conn,
                    "Person",
                    duplicate.id,
                    snapshot(duplicate)?,
                    ctx,
                )
                .await?;
        }

        Ok(stored)
    }

    fn merge_committed(&self, survivor_id: Uuid, duplicate_id: Uuid) {
        self.publish_event(crate::streaming::PersonEvent::Merged {
            source_id: duplicate_id,
            target_id: survivor_id,
            timestamp: Utc::now(),
        });
        self.publish_event(crate::streaming::PersonEvent::Deleted {
            person_id: duplicate_id,
            timestamp: Utc::now(),
        });
    }

    /// Soft-delete by stamping `deleted_at`/`deleted_by`; child rows are
    /// retained. The DELETE audit row commits with it, then a `Deleted`
    /// event is published.
    async fn delete(&self, id: &Uuid, ctx: &AuditContext) -> Result<()> {
        // Soft delete: stamp `deleted_at`/`deleted_by` and restamp the
        // digests (PE-D1), in one transaction under either transport, so
        // no reader sees the new stamp with the old digests. Under the
        // outbox transport the `deleted` outbox row commits with them.
        // The old values are read under the row lock, so a delete that waits
        // for an erasure cannot audit or announce what was erased.
        let mut txn = self.db.begin().await?;
        let old_person = lock_live(&mut txn, *id).await?;
        apply_soft_delete_row(&mut txn, id, ctx).await?;
        self.enqueue_outbox(&mut txn, &old_person, EventKind::Deleted)
            .await?;
        if let Some(ref audit_log) = self.audit_log {
            audit_log
                .log_delete_on(&mut *txn, "Person", *id, snapshot(&old_person)?, ctx)
                .await?;
        }
        txn.commit().await?;

        // Publish event
        self.publish_event(crate::streaming::PersonEvent::Deleted {
            person_id: *id,
            timestamp: Utc::now(),
        });

        Ok(())
    }

    /// SQL `LIKE` search over lowercased family name; resolves each
    /// matched person id to a full record. (Tantivy is the richer path.)
    async fn search(&self, query: &str) -> Result<Vec<Person>> {
        // SEC-G4: escape the caller's `LIKE` metacharacters (`%`, `_`, `\`)
        // before wrapping in the `%…%` contains-pattern, so a query of `%`
        // (matches every row) or `_`×N (forces an expensive scan) is treated
        // literally rather than as a wildcard. The value is already a bound
        // parameter (no SQL injection); this closes the wildcard-injection /
        // DoS vector. Postgres `LIKE` treats `\` as the escape char.
        let search_pattern = format!("%{}%", escape_like(&query.to_lowercase()));

        let person_ids = sqlx::query_scalar!(
            "SELECT DISTINCT person_id FROM person_names WHERE LOWER(family) LIKE $1",
            search_pattern,
        )
        .fetch_all(&self.db)
        .await?;

        let mut persons = Vec::new();
        for person_id in person_ids {
            if let Some(person) = self.get_by_id(&person_id).await? {
                persons.push(person);
            }
        }

        Ok(persons)
    }

    /// Page through active, non-deleted persons, hydrating each to a full
    /// record. (One follow-up `get_by_id` per row — fine for modest pages.)
    async fn ids_sharing_name(
        &self,
        family: &str,
        given: Option<&str>,
        birth_date: Option<chrono::NaiveDate>,
        limit: i64,
    ) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar!(
            r#"SELECT p.id AS "id!"
             FROM persons p JOIN person_names n ON n.person_id = p.id
             WHERE p.deleted_at IS NULL AND LOWER(n.family) = LOWER($1)
               AND (p.birth_date = $2 OR LOWER(n.given[1]) = LOWER($3))
             GROUP BY p.id, p.birth_date
             ORDER BY (p.birth_date = $2) IS TRUE DESC, p.id
             LIMIT $4"#,
            family,
            birth_date,
            given,
            limit,
        )
        .fetch_all(&self.db)
        .await?)
    }

    async fn ids_sharing_identifier(&self, keys: &[String], limit: i64) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar!(
            r#"SELECT p.id AS "id!" FROM persons p
               WHERE p.deleted_at IS NULL
                 AND LOWER(REGEXP_REPLACE(p.tax_id, '[^0-9A-Za-z]', '', 'g')) = ANY($1)
             UNION
             SELECT p.id FROM person_identifiers i JOIN persons p ON p.id = i.person_id
               WHERE p.deleted_at IS NULL
                 AND LOWER(REGEXP_REPLACE(i.value, '[^0-9A-Za-z]', '', 'g')) = ANY($1)
             UNION
             SELECT p.id FROM person_documents d JOIN persons p ON p.id = d.person_id
               WHERE p.deleted_at IS NULL
                 AND LOWER(REGEXP_REPLACE(d.number, '[^0-9A-Za-z]', '', 'g')) = ANY($1)
             LIMIT $2"#,
            keys,
            limit,
        )
        .fetch_all(&self.db)
        .await?)
    }

    async fn list_active_after(&self, after: Option<Uuid>, limit: u64) -> Result<Vec<Person>> {
        let ids = sqlx::query_scalar!(
            "SELECT id FROM persons
             WHERE deleted_at IS NULL AND active = true
               AND ($1::uuid IS NULL OR id > $1)
             ORDER BY id ASC
             LIMIT $2",
            after,
            to_i64(limit),
        )
        .fetch_all(&self.db)
        .await?;
        let mut persons = Vec::new();
        for id in ids {
            if let Some(person) = self.get_by_id(&id).await? {
                persons.push(person);
            }
        }
        Ok(persons)
    }

    async fn row_exists(&self, id: &Uuid) -> Result<bool> {
        Ok(sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM persons WHERE id = $1) AS "exists!""#,
            id,
        )
        .fetch_one(&self.db)
        .await?)
    }

    async fn list_active(&self, limit: u64, offset: u64) -> Result<Vec<Person>> {
        // `ORDER BY id` is load-bearing, not cosmetic: without an explicit
        // ORDER BY, Postgres does not guarantee a stable row order across
        // repeated `LIMIT`/`OFFSET` queries, so a caller paginating through
        // every page (bulk export; the link-graph suggestion job's
        // person/worker enumeration, T-31) could silently skip or duplicate
        // rows between pages. Ordering by the primary key is cheap (already
        // indexed) and gives every page a deterministic, non-overlapping
        // slice.
        let ids = sqlx::query_scalar!(
            "SELECT id FROM persons
             WHERE deleted_at IS NULL AND active = true
             ORDER BY id ASC
             LIMIT $1 OFFSET $2",
            to_i64(limit),
            to_i64(offset),
        )
        .fetch_all(&self.db)
        .await?;

        let mut persons = Vec::new();
        for id in ids {
            if let Some(person) = self.get_by_id(&id).await? {
                persons.push(person);
            }
        }

        Ok(persons)
    }
}

/// One `persons` row's stored digests and soft-delete stamp, as
/// `/api/records/verify` and `integrity_resign` read them.
#[derive(Debug, Clone)]
pub struct StoredDigests {
    /// The record's id.
    pub id: Uuid,
    /// The stored SHA-256 content hash.
    pub content_hash: Option<String>,
    /// The stored SHA-3 content hash.
    pub content_hash_sha3: Option<String>,
    /// The stored keyed MAC.
    pub content_mac: Option<String>,
    /// The soft-delete stamp.
    pub deleted_at: Option<DateTime<Utc>>,
}

/// One record **as stored**, soft-deleted or not, with its stored digests:
/// the input a check of a row's digests needs, including the deleted rows
/// `/api/records/verify` skips (the PE-D1 test reads them through this).
/// `None` when no row has `id`.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if a query fails.
pub async fn stored_record(db: &PgPool, id: Uuid) -> Result<Option<(Person, StoredDigests)>> {
    let mut conn = db.acquire().await?;
    let Some(row) = fetch_person_row(&mut conn, id, true).await? else {
        return Ok(None);
    };
    let digests = StoredDigests {
        id: row.id,
        content_hash: row.content_hash.clone(),
        content_hash_sha3: row.content_hash_sha3.clone(),
        content_mac: row.content_mac.clone(),
        deleted_at: row.deleted_at,
    };
    let person = assemble(&mut conn, row).await?;
    Ok(Some((person, digests)))
}

/// The `limit` most recently updated `persons` rows' stored digests, for
/// `/api/records/verify`.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn rows_for_verification(db: &PgPool, limit: i64) -> Result<Vec<StoredDigests>> {
    let rows = sqlx::query_as!(
        StoredDigests,
        "SELECT id, content_hash, content_hash_sha3, content_mac, deleted_at
         FROM persons
         ORDER BY updated_at DESC
         LIMIT $1",
        limit,
    )
    .fetch_all(db)
    .await?;
    Ok(rows)
}

/// One page of [`rows_for_verification`]'s rows in id order, after `after`
/// (the nil id starts). Following the last id of each page covers every row
/// (AUD-C13).
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn rows_for_verification_after(
    db: &PgPool,
    after: Uuid,
    limit: i64,
) -> Result<Vec<StoredDigests>> {
    let rows = sqlx::query_as!(
        StoredDigests,
        "SELECT id, content_hash, content_hash_sha3, content_mac, deleted_at
         FROM persons
         WHERE id > $1
         ORDER BY id
         LIMIT $2",
        after,
        limit,
    )
    .fetch_all(db)
    .await?;
    Ok(rows)
}

/// The person `id` as stored, soft-deleted or not, for integrity
/// verification and re-signing. `get_by_id` hides a soft-deleted row, so
/// reading through it left deleted records unchecked (AUD-C11).
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if a query fails.
pub async fn read_for_verification(db: &PgPool, id: Uuid) -> Result<Option<Person>> {
    let mut conn = db.acquire().await?;
    read_person(&mut conn, id, true).await
}

/// Up to `limit` `persons` rows carrying a MAC, in id order — the
/// `integrity_resign` task's walk.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn rows_with_content_mac(db: &PgPool, limit: u64) -> Result<Vec<StoredDigests>> {
    let rows = sqlx::query_as!(
        StoredDigests,
        "SELECT id, content_hash, content_hash_sha3, content_mac, deleted_at
         FROM persons
         WHERE content_mac IS NOT NULL
         ORDER BY id ASC
         LIMIT $1",
        to_i64(limit),
    )
    .fetch_all(db)
    .await?;
    Ok(rows)
}

/// Replace one person's MAC, the only column `integrity_resign` writes.
/// No matching row is an error.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the update fails or matches no
/// row.
pub async fn set_content_mac(db: &PgPool, id: Uuid, mac: Option<String>) -> Result<()> {
    let done = sqlx::query!("UPDATE persons SET content_mac = $2 WHERE id = $1", id, mac)
        .execute(db)
        .await?;
    if done.rows_affected() == 0 {
        return Err(not_updated());
    }
    Ok(())
}

/// How many rows `persons` holds, deleted or not.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn count_persons(db: &PgPool) -> Result<u64> {
    let n = sqlx::query_scalar!(r#"SELECT count(*) AS "n!" FROM persons"#)
        .fetch_one(db)
        .await?;
    Ok(u64::try_from(n).unwrap_or(0))
}

/// The ids of the persons holding identifier `(system, value)`, deleted or
/// not, for the bulk import's stable-key lookup, on a pool or on the
/// import's own transaction.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn person_ids_with_identifier(
    conn: impl Into<axa::postgres_sqlx::Db<'_>>,
    system: &str,
    value: &str,
) -> Result<Vec<Uuid>> {
    let mut conn = conn.into().acquire().await?;
    let ids = sqlx::query_scalar!(
        "SELECT person_id FROM person_identifiers WHERE system = $1 AND value = $2",
        system,
        value,
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(ids)
}

/// Minimal projection of a `persons` row used by [`search_changes_after`]
/// to decide whether a replica should upsert or delete the document in
/// its local Tantivy index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchChangeRow {
    /// Person identifier.
    pub id: Uuid,
    /// Id of the transaction that last wrote the row.
    pub change_xid: i64,
    /// Whether the person record is active.
    pub active: bool,
    /// Soft-delete / Art. 17 erasure timestamp, if any.
    pub deleted_at: Option<DateTime<Utc>>,
}

/// Ids of the persons that belong in the search index (active and not
/// deleted, as the catch-up loop has it), in id order, `limit` of them
/// after `after`.
///
/// # Errors
///
/// When the query fails.
pub async fn ids_to_index(
    db: &sqlx::PgPool,
    after: Option<uuid::Uuid>,
    limit: i64,
) -> crate::Result<Vec<uuid::Uuid>> {
    Ok(sqlx::query_scalar!(
        "SELECT id FROM persons
         WHERE deleted_at IS NULL AND active AND ($1::uuid IS NULL OR id > $1)
         ORDER BY id LIMIT $2",
        after,
        limit,
    )
    .fetch_all(db)
    .await?)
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

/// Read the current [`SearchSnapshot`]. Take it before reading changes.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn search_snapshot(db: &PgPool) -> Result<SearchSnapshot> {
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
/// Returns [`crate::Error::Database`] if the update fails.
pub async fn restamp_foreign_search_changes(db: &PgPool) -> Result<u64> {
    let done = sqlx::query!(
        "UPDATE person_search_changes
         SET change_xid = pg_current_xact_id()::text::bigint
         WHERE change_xid >= pg_snapshot_xmax(pg_current_snapshot())::text::bigint"
    )
    .execute(db)
    .await?;
    Ok(done.rows_affected())
}

/// Return up to `limit` `persons` rows after the `(change_xid, id)` pair `after` and below
/// transaction id `before_xid`, in `(change_xid, id)` order.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn search_changes_after(
    db: &PgPool,
    after: (i64, Uuid),
    before_xid: i64,
    limit: u64,
) -> Result<Vec<SearchChangeRow>> {
    let rows = sqlx::query_as!(
        SearchChangeRow,
        "SELECT p.id, c.change_xid, p.active, p.deleted_at
         FROM person_search_changes c
         JOIN persons p ON p.id = c.person_id
         WHERE (c.change_xid, c.person_id) > ($1, $2) AND c.change_xid < $3
         ORDER BY c.change_xid, c.person_id
         LIMIT $4",
        after.0,
        after.1,
        before_xid,
        to_i64(limit),
    )
    .fetch_all(db)
    .await?;
    Ok(rows)
}

/// Database search freshness relative to a replica's cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchLagSnapshot {
    /// Rows after the cursor that the replica has not applied.
    pub pending_records: i64,
    /// Age of the oldest of them, in seconds.
    pub oldest_pending_seconds: Option<f64>,
}

/// Count the rows after the `(change_xid, id)` pair `after`, leaving out those
/// `applied` (id to `change_xid`) at their current version.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn search_lag_snapshot<S: std::hash::BuildHasher>(
    db: &PgPool,
    after: (i64, Uuid),
    applied: &HashMap<Uuid, i64, S>,
) -> Result<SearchLagSnapshot> {
    let (ids, versions): (Vec<Uuid>, Vec<i64>) = applied.iter().map(|(k, v)| (*k, *v)).unzip();
    let row = sqlx::query_as!(
        SearchLagSnapshot,
        r#"SELECT COUNT(*) AS "pending_records!",
                  EXTRACT(EPOCH FROM now() - MIN(p.updated_at))::float8
                      AS oldest_pending_seconds
           FROM person_search_changes c
           JOIN persons p ON p.id = c.person_id
           WHERE (c.change_xid, c.person_id) > ($1, $2)
             AND NOT EXISTS (
                 SELECT 1 FROM unnest($3::uuid[], $4::bigint[]) AS a(id, xid)
                 WHERE a.id = c.person_id AND a.xid = c.change_xid
             )"#,
        after.0,
        after.1,
        &ids,
        &versions,
    )
    .fetch_one(db)
    .await?;
    Ok(row)
}

/// DB-gated (`#[ignore]`) atomicity tests for the outbox write path.
/// They require a migrated `PostgreSQL` via `DB_URL` and are skipped
/// by a bare `cargo test`; run with
/// `DB_URL=… cargo test --lib -- --ignored`. They must COMPILE
/// under a bare `cargo test --lib`.
#[cfg(test)]
mod tests {
    use super::{AuditContext, MergeWrite, PersonRepository, PgPersonRepository, escape_like};
    use crate::db::outbox::Model as OutboxRow;
    use crate::models::{Gender, HumanName, Person};
    use crate::streaming::EventTransport;
    use sqlx::PgPool;

    /// SEC-G4: `LIKE` wildcards in a search query are neutralised so they
    /// match literally and cannot scan every row (`%`) or force pathological
    /// work (`_`). Pure, DB-free.
    #[test]
    fn escape_like_neutralises_wildcards() {
        assert_eq!(escape_like("smith"), "smith");
        assert_eq!(escape_like("100%"), "100\\%");
        assert_eq!(escape_like("a_b"), "a\\_b");
        // Backslash is escaped first so it can't re-enable a wildcard.
        assert_eq!(escape_like("a\\%"), "a\\\\\\%");
    }

    async fn connect() -> PgPool {
        let url = std::env::var("DB_URL").expect("DB_URL must be set for DB tests");
        PgPool::connect(&url).await.expect("connect to DB_URL")
    }

    fn a_person(family: &str) -> Person {
        Person::new(
            HumanName {
                use_type: None,
                family: family.to_string(),
                given: vec!["Test".to_string()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Unknown,
        )
    }

    /// Merge `duplicate` into `survivor` as they are stored, folding nothing.
    async fn merge(
        repo: &PgPersonRepository,
        survivor: &Person,
        duplicate: &Person,
        ctx: &AuditContext,
    ) -> crate::Result<Person> {
        let mut txn = repo.db.begin().await?;
        let (Some(survivor), Some(duplicate)) = repo
            .lock_for_merge(&mut txn, &survivor.id, &duplicate.id)
            .await?
        else {
            panic!("both records are live");
        };
        let write = MergeWrite {
            survivor: &survivor,
            duplicate: &duplicate,
            merged: &survivor,
        };
        let merged = repo.merge_on(&mut txn, write, ctx).await?;
        txn.commit().await?;
        repo.merge_committed(merged.id, duplicate.id);
        Ok(merged)
    }

    /// Create writes a `created` outbox row in the same transaction as the
    /// entity rows.
    #[tokio::test]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn create_enqueues_a_created_outbox_row() {
        let db = connect().await;
        let repo = PgPersonRepository::new(db.clone()).with_transport(EventTransport::Outbox);

        let person = repo
            .create(&a_person("Created"), &AuditContext::default())
            .await
            .unwrap();

        let rows = OutboxRow::rows_for(&db, person.id, Some("created"))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "one created outbox row for the new person");
        assert_eq!(rows[0].entity, "person");
    }

    /// Merge writes, in one transaction: a `merged` outbox row for the
    /// survivor carrying the duplicate's pid in `merged_from`, plus a
    /// `deleted` outbox row for the duplicate.
    #[tokio::test]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn merge_enqueues_merged_with_merged_from_and_deleted() {
        let db = connect().await;
        let repo = PgPersonRepository::new(db.clone()).with_transport(EventTransport::Outbox);

        let survivor = repo
            .create(&a_person("Survivor"), &AuditContext::default())
            .await
            .unwrap();
        let duplicate = repo
            .create(&a_person("Duplicate"), &AuditContext::default())
            .await
            .unwrap();

        let merged = merge(&repo, &survivor, &duplicate, &AuditContext::default())
            .await
            .unwrap();
        assert_eq!(merged.id, survivor.id);

        // Survivor: exactly one `merged` row, carrying the duplicate pid.
        let merged_rows = OutboxRow::rows_for(&db, survivor.id, Some("merged"))
            .await
            .unwrap();
        assert_eq!(merged_rows.len(), 1, "one merged outbox row for survivor");
        assert_eq!(
            merged_rows[0].payload["merged_from"],
            serde_json::json!(duplicate.id.to_string()),
            "merged row carries the duplicate's pid"
        );

        // Duplicate: a `deleted` row.
        let deleted_rows = OutboxRow::rows_for(&db, duplicate.id, Some("deleted"))
            .await
            .unwrap();
        assert_eq!(
            deleted_rows.len(),
            1,
            "one deleted outbox row for duplicate"
        );
    }

    /// SEC-B10: the merge audit rows commit **with** the merge — after a
    /// successful merge there is an `UPDATE` audit row for the survivor and a
    /// `DELETE` audit row for the duplicate (written in-transaction, not
    /// best-effort post-commit). SEC-B8: both rows carry the real actor who
    /// initiated the merge, not the hard-coded `"system"` default.
    #[tokio::test]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn merge_writes_the_audit_rows_in_transaction() {
        use crate::db::audit::AuditLogRepository;

        let db = connect().await;
        let audit = std::sync::Arc::new(AuditLogRepository::new(db.clone()));
        let repo = PgPersonRepository::new(db.clone()).with_audit_log(audit.clone());

        let survivor = repo
            .create(&a_person("AuditSurvivor"), &AuditContext::default())
            .await
            .unwrap();
        let duplicate = repo
            .create(&a_person("AuditDuplicate"), &AuditContext::default())
            .await
            .unwrap();

        let actor_ctx = AuditContext {
            user_id: Some("operator-merge-42".to_string()),
            ip_address: None,
            user_agent: None,
        };
        merge(&repo, &survivor, &duplicate, &actor_ctx)
            .await
            .unwrap();

        let survivor_update = audit
            .rows_for(None, survivor.id, Some("UPDATE"))
            .await
            .unwrap();
        assert!(
            !survivor_update.is_empty(),
            "an UPDATE audit row for the merged survivor must exist"
        );
        assert_eq!(
            survivor_update[0].user_id.as_deref(),
            Some("operator-merge-42"),
            "the merge's UPDATE audit row must carry the real actor, not \"system\""
        );

        let duplicate_delete = audit
            .rows_for(None, duplicate.id, Some("DELETE"))
            .await
            .unwrap();
        assert!(
            !duplicate_delete.is_empty(),
            "a DELETE audit row for the merged-away duplicate must exist"
        );
        assert_eq!(
            duplicate_delete[0].user_id.as_deref(),
            Some("operator-merge-42"),
            "the merge's DELETE audit row must carry the real actor, not \"system\""
        );
    }

    /// SEC-B8: `create`/`update` thread the caller's real `AuditContext`
    /// into the per-row `CREATE`/`UPDATE` audit rows, instead of the
    /// previously-hard-coded `"system"` actor built inside the repository.
    #[tokio::test]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn create_and_update_audit_rows_carry_the_real_actor() {
        use crate::db::audit::AuditLogRepository;

        let db = connect().await;
        let audit = std::sync::Arc::new(AuditLogRepository::new(db.clone()));
        let repo = PgPersonRepository::new(db.clone()).with_audit_log(audit.clone());

        let create_ctx = AuditContext {
            user_id: Some("operator-create-7".to_string()),
            ip_address: None,
            user_agent: None,
        };
        let mut person = repo
            .create(&a_person("RealActorCreate"), &create_ctx)
            .await
            .unwrap();

        let create_rows = audit
            .rows_for(None, person.id, Some("CREATE"))
            .await
            .unwrap();
        assert_eq!(create_rows.len(), 1, "one CREATE audit row");
        assert_eq!(
            create_rows[0].user_id.as_deref(),
            Some("operator-create-7"),
            "CREATE audit row must carry the real actor, not \"system\""
        );

        let update_ctx = AuditContext {
            user_id: Some("operator-update-9".to_string()),
            ip_address: None,
            user_agent: None,
        };
        person.name.family = "RealActorCreateRenamed".to_string();
        repo.update(&person, &update_ctx).await.unwrap();

        let update_rows = audit
            .rows_for(None, person.id, Some("UPDATE"))
            .await
            .unwrap();
        assert_eq!(update_rows.len(), 1, "one UPDATE audit row");
        assert_eq!(
            update_rows[0].user_id.as_deref(),
            Some("operator-update-9"),
            "UPDATE audit row must carry the real actor, not \"system\""
        );
    }
}
