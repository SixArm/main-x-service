//! Database access — the connection pool, the migrator, and the
//! repository. **Every SQL statement this service runs is in this
//! directory** (spec/tech-stack §5.2), written as a `sqlx::query!` /
//! `query_as!` / `query_scalar!` literal so the compiler checks it against
//! the schema.
//!
//! [`PgCourseRepository`] round-trips a domain [`Course`] against the
//! relational schema: scalar fields live on the `courses` row; the
//! string-list fields live in `course_text_values`, the two credentials in
//! `course_credentials`, and `identifiers` and `links` in their own child
//! tables. Sub-resources (`instances`, `syllabus_sections`) have their own
//! dedicated API surface and are intentionally not loaded with a course.

mod convert;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgConnection, PgPool};
use std::collections::HashMap;
use uuid::Uuid;

use crate::Result;
use crate::config::DatabaseConfig;
use crate::db::outbox::OutboxInsert;
use crate::models::{
    Course, CourseIdentifier, CourseInstance, CourseInstanceStatus, CourseLink, CourseMode,
    CourseStatus, DecideOutcome, EducationalLevel, IdentifierType, InteractivityType,
    LearningResourceType, LinkType, MergeRecord, NewReviewItem, ReviewQueueItem, ReviewStatus,
    Schedule, canonical_pair,
};
use crate::streaming::EventTransport;
use crate::streaming::envelope::EventKind;

pub mod audit;
pub mod models;
pub mod outbox;

use models::{
    CourseCredentialRow, CourseInstanceRow, CourseRow, CourseTextValueRow, ReviewQueueRow,
};

/// The schema migrations: the plain SQL files under `migrations/`, one
/// `<version>_<name>.up.sql` / `.down.sql` pair each, embedded at build
/// time. `course-service db migrate | down | reset | status` and the boot
/// auto-migrate run these through `axa::postgres_sqlx`.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Open a connection pool from a `DatabaseConfig`.
///
/// # Errors
///
/// Returns [`enum@crate::Error`] if the pool cannot connect to the
/// configured database URL.
pub async fn create_connection(config: &DatabaseConfig) -> Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(config.max_connections)
        .min_connections(config.min_connections)
        .connect(&config.url)
        .await
        .map_err(|e| crate::Error::Pool(e.to_string()))
}

/// The sub-resource rows a merge moved to the survivor, by id, sorted.
#[derive(Debug, Clone, Default)]
pub struct MovedChildren {
    /// Course instances that were not deleted.
    pub instances: Vec<Uuid>,
    /// Syllabus sections, with their parent links and positions unchanged.
    pub syllabus_sections: Vec<Uuid>,
}

/// How a merge folds the duplicate (second) into the survivor (first): the
/// survivor to store, and the history row that says what moved. An error
/// refuses the merge, and nothing is written.
pub type MergeFold<'a> =
    dyn Fn(&Course, &Course, &MovedChildren) -> Result<(Course, MergeRecord)> + Send + Sync + 'a;

/// What [`CourseRepository::merge`] committed.
#[derive(Debug, Clone)]
pub struct MergeOutcome {
    /// The survivor as it was read under the lock.
    pub main_before: Course,
    /// The duplicate as it was read under the lock, before its deletion.
    pub duplicate: Course,
    /// The survivor as stored.
    pub survivor: Course,
    /// The stored history row.
    pub record: MergeRecord,
}

/// Repository for Course CRUD.
///
/// `dyn`-compatibility provided by `async_trait` (object-safety
/// blocks plain `async fn` in trait methods until we move to RPITIT).
#[async_trait::async_trait]
pub trait CourseRepository: Send + Sync {
    /// Insert a new course (plus its identifier/link child rows).
    async fn create(&self, course: &Course) -> Result<Course>;
    /// Fetch a course by id, returning `None` if absent or soft-deleted.
    async fn get_by_id(&self, id: &Uuid) -> Result<Option<Course>>;
    /// Update an existing course, replacing its child rows.
    async fn update(&self, course: &Course) -> Result<Course>;
    /// Soft-delete a course (sets `deleted_at`, clears `active`), or
    /// [`crate::Error::NotFound`] when it is not there to delete.
    async fn soft_delete(&self, id: &Uuid) -> Result<()>;
    /// Ids of courses not deleted sharing a deterministic identifier with
    /// `probe`, or offered by its provider under its course code; `limit` at
    /// most.
    async fn ids_sharing_identifier(&self, probe: &Course, limit: i64) -> Result<Vec<Uuid>>;
    /// Ids of courses not deleted named `name`, ignoring case, and offered
    /// by `provider` when one is given; `limit` at most.
    async fn ids_with_name(
        &self,
        name: &str,
        provider: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<Uuid>>;
    /// List non-deleted courses, newest first, with limit/offset paging.
    async fn list(&self, limit: u64, offset: u64) -> Result<Vec<Course>>;

    /// Up to `limit` courses not deleted with an id above `after`, in id
    /// order. Unlike an offset, a position holds when rows are deleted, so a
    /// walk reads every record that stays active throughout (AUD-M22).
    async fn list_after(&self, after: Option<Uuid>, limit: u64) -> Result<Vec<Course>>;

    // CourseInstance sub-resource (T-8, FR-10..FR-13).
    /// List a course's non-deleted instances (FR-10 ordering applied).
    async fn list_instances(&self, course_id: &Uuid) -> Result<Vec<CourseInstance>>;
    /// Fetch one instance scoped to its parent course.
    async fn get_instance(
        &self,
        course_id: &Uuid,
        instance_id: &Uuid,
    ) -> Result<Option<CourseInstance>>;
    /// Insert a new instance under its parent course, or
    /// [`crate::Error::NotFound`] when that course is deleted.
    async fn create_instance(&self, instance: &CourseInstance) -> Result<CourseInstance>;
    /// Update an existing instance.
    async fn update_instance(&self, instance: &CourseInstance) -> Result<CourseInstance>;
    /// Soft-delete one instance scoped to its parent course.
    async fn soft_delete_instance(&self, course_id: &Uuid, instance_id: &Uuid) -> Result<()>;

    /// Merge `duplicate_id` into `main_id` **in one transaction** (FR-8).
    ///
    /// Locks both rows, reads both courses under the lock, moves the
    /// duplicate's live instances and its syllabus sections to the survivor,
    /// stores the survivor `fold` returns, soft-deletes the duplicate and
    /// inserts the `course_merge_records` row. Under the outbox transport it
    /// also enqueues a `Merged` outbox row for the survivor (carrying the
    /// duplicate's pid via `merged_from`) and a `Deleted` one for the
    /// duplicate. Returns [`crate::Error::Conflict`], having written
    /// nothing, when either course is not active, and `fold`'s own error,
    /// also having written nothing, when it refuses the pair.
    async fn merge(
        &self,
        main_id: &Uuid,
        duplicate_id: &Uuid,
        fold: &MergeFold<'_>,
    ) -> Result<MergeOutcome>;

    // Persisted review queue (T-27, `course_match_scores`).
    /// Insert-or-refresh review-queue candidate pairs and return the
    /// stored rows. Pair order is normalized to [`canonical_pair`]
    /// before write, so `(a, b)` and `(b, a)` upsert the same row: a
    /// re-scan refreshes the score columns but never touches a
    /// previously-decided row's `status`.
    async fn upsert_review_items(&self, items: &[NewReviewItem]) -> Result<Vec<ReviewQueueItem>>;
    /// List stored review-queue items, newest first, optionally
    /// filtered by `status`: up to `limit` rows after skipping `offset`.
    async fn list_review_items(
        &self,
        status: Option<ReviewStatus>,
        offset: u64,
        limit: u64,
    ) -> Result<Vec<ReviewQueueItem>>;
    /// Record an operator decision on one `Pending` review item.
    /// First-writer-wins: only a `Pending` row transitions.
    async fn decide_review_item(
        &self,
        id: Uuid,
        status: ReviewStatus,
        reviewed_by: Option<&str>,
    ) -> Result<DecideOutcome>;
}

/// sqlx-backed [`CourseRepository`] implementation over a `PostgreSQL`
/// connection pool.
pub struct PgCourseRepository {
    /// The shared connection pool.
    db: PgPool,
    /// Which event transport is active (durable event bus, Phase 2).
    /// [`EventTransport::Memory`] (default) keeps only the post-commit
    /// in-memory publish (done by the handlers); [`EventTransport::Outbox`]
    /// additionally writes one `course_outbox` row **inside** each write's
    /// transaction.
    transport: EventTransport,
}

impl PgCourseRepository {
    /// Wrap an existing connection pool in a repository, with the default
    /// [`EventTransport::Memory`] transport (behaviour unchanged from
    /// before the outbox landed).
    #[must_use]
    pub fn new(db: PgPool) -> Self {
        Self {
            db,
            transport: EventTransport::Memory,
        }
    }

    /// Builder: select the event transport (see [`EventTransport`]).
    /// `AppState` wires this from `COURSE_EVENT_TRANSPORT` via
    /// [`crate::streaming::transport`].
    #[must_use]
    pub fn with_transport(mut self, transport: EventTransport) -> Self {
        self.transport = transport;
        self
    }

    /// When the outbox transport is active, enqueue one `course_outbox`
    /// row for `kind` applied to `course` **on `conn`** — pass the open
    /// transaction so the row commits with the entity write (the outbox
    /// atomicity guarantee). A no-op under [`EventTransport::Memory`].
    async fn enqueue_outbox(
        &self,
        conn: &mut PgConnection,
        course: &Course,
        kind: EventKind,
    ) -> Result<()> {
        if self.transport.is_outbox() {
            OutboxInsert::for_event(course, kind)?
                .insert_on(conn)
                .await?;
        }
        Ok(())
    }

    /// Read one `courses` row by id, soft-deleted or not.
    async fn find_row(&self, id: Uuid) -> Result<Option<CourseRow>> {
        let mut conn = self.db.acquire().await?;
        find_course_row(&mut conn, id).await
    }

    /// Load a course's child collections and assemble the domain
    /// [`Course`].
    async fn hydrate(&self, row: CourseRow) -> Result<Course> {
        let mut conn = self.db.acquire().await?;
        hydrate_on(&mut conn, row).await
    }

    /// Read one `course_instances` row by id, scoped to its parent course,
    /// soft-deleted or not.
    async fn find_instance_row(
        &self,
        course_id: Uuid,
        instance_id: Uuid,
    ) -> Result<Option<CourseInstanceRow>> {
        let row = sqlx::query_as!(
            CourseInstanceRow,
            "SELECT id, course_id, name, course_mode, status, location, location_id,
                    maximum_attendee_capacity, enrolled_count, enrollment_opens,
                    enrollment_closes, schedule_start_date, schedule_end_date,
                    schedule_time_zone, schedule_recurrence, created_at, updated_at, deleted_at
             FROM course_instances
             WHERE id = $1 AND course_id = $2",
            instance_id,
            course_id,
        )
        .fetch_optional(&self.db)
        .await?;
        Ok(row)
    }
}

/// Read one `courses` row by id on `conn`, soft-deleted or not.
async fn find_course_row(conn: &mut PgConnection, id: Uuid) -> Result<Option<CourseRow>> {
    let row = sqlx::query_as!(
        CourseRow,
        "SELECT id, name, content_hash, content_hash_sha3, content_mac, description,
                    disambiguating_description, url, additional_type, audience, license,
                    typical_age_range, time_required, version, is_accessible_for_free,
                    educational_level, educational_use, learning_resource_type,
                    interactivity_type, course_code, number_of_credits,
                    total_historical_enrollment, status, active, provider_id,
                    created_at, updated_at, deleted_at
             FROM courses
             WHERE id = $1",
        id,
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row)
}

/// Load a course's child collections on `conn` and assemble the domain
/// [`Course`].
async fn hydrate_on(conn: &mut PgConnection, row: CourseRow) -> Result<Course> {
    let id = row.id;
    let identifiers = load_identifiers(conn, id).await?;
    let links = load_links(conn, id).await?;
    let (text_values, credentials) = load_course_collections(conn, id).await?;
    hydrate_course(row, identifiers, links, &text_values, &credentials)
}

/// The assembled course `id` as stored, read on `conn`, or `None` when it
/// is absent or soft-deleted. It assembles as [`read_stored_course`] does,
/// so the record a digest covers is exactly the record
/// `GET /api/records/verify` reassembles.
async fn read_course(conn: &mut PgConnection, id: Uuid) -> Result<Option<Course>> {
    // Soft-deleted rows read as absent — callers never see them.
    Ok(read_stored_course(conn, id)
        .await?
        .filter(|course| course.deleted_at.is_none()))
}

/// The assembled course `id` as stored, soft-deleted or not.
async fn read_stored_course(conn: &mut PgConnection, id: Uuid) -> Result<Option<Course>> {
    let Some(row) = find_course_row(conn, id).await? else {
        return Ok(None);
    };
    Ok(Some(hydrate_on(conn, row).await?))
}

/// The course `id` as stored, for integrity verification. `get_by_id`
/// hides a soft-deleted row, so reading through it left deleted records
/// unchecked (AUD-C12).
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if a query fails.
pub async fn read_for_verification(db: &PgPool, id: Uuid) -> Result<Option<Course>> {
    let mut conn = db.acquire().await?;
    read_stored_course(&mut conn, id).await
}

/// Stamp course `id`'s three digests over the record **as stored**, on
/// the write's own connection, so they commit with the write (INT-V1).
///
/// Digesting the domain value a caller passed in is what made every fresh
/// record fail verification: Postgres keeps microseconds, so a caller's
/// nanosecond `created_at` / `updated_at` read back as a different value
/// from the one hashed. Reading the record back inside the transaction
/// makes the digest cover what verification will recompute, whatever the
/// database normalised. `courses` has no `updated_at` trigger, and this
/// `UPDATE` touches only the digest columns, so the stamp changes nothing
/// it digests.
///
/// # Errors
/// When the record cannot be read back or the stamp fails.
async fn stamp_digests(conn: &mut PgConnection, id: Uuid) -> Result<()> {
    let stored = read_stored_course(conn, id)
        .await?
        .ok_or_else(|| crate::Error::Database("course not found while stamping digests".into()))?;
    let digests = crate::compliance::record_integrity::digests(
        &crate::compliance::record_integrity::RecordInput {
            id: stored.id,
            course: &stored,
            active: stored.active,
        },
    );
    let done = sqlx::query!(
        "UPDATE courses SET content_hash = $2, content_hash_sha3 = $3, content_mac = $4
         WHERE id = $1",
        id,
        digests.sha256,
        digests.sha3,
        digests.mac,
    )
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(crate::Error::Database(
            "course digests not stamped: no such row".into(),
        ));
    }
    Ok(())
}

#[async_trait::async_trait]
impl CourseRepository for PgCourseRepository {
    async fn create(&self, course: &Course) -> Result<Course> {
        // One transaction so the parent row and every child collection
        // (identifiers, links, text-values, credentials) commit atomically.
        let mut txn = self.db.begin().await?;
        insert_course_row(&mut txn, &course_row(course, false)?).await?;
        insert_identifiers(&mut txn, course.id, &course.identifiers).await?;
        insert_links(&mut txn, course.id, &course.links).await?;
        insert_course_collections(&mut txn, course).await?;
        // Digests over the record as stored, in this transaction (INT-V1).
        stamp_digests(&mut txn, course.id).await?;
        // Durable event bus (Phase 2): under the outbox transport, write
        // the `course_outbox` row **inside this same transaction**, before
        // the commit, so the entity rows and the event commit atomically
        // (or roll back together). A no-op under the memory transport,
        // which keeps the post-commit in-memory publish in the handler.
        self.enqueue_outbox(&mut txn, course, EventKind::Created)
            .await?;
        txn.commit().await?;
        // Re-read through the normal hydrate path so the returned value
        // reflects exactly what was persisted (defaults, ordering, etc).
        self.get_by_id(&course.id)
            .await?
            .ok_or_else(|| crate::Error::Database("course not found after insert".into()))
    }

    async fn get_by_id(&self, id: &Uuid) -> Result<Option<Course>> {
        let mut conn = self.db.acquire().await?;
        read_course(&mut conn, *id).await
    }

    async fn ids_sharing_identifier(&self, probe: &Course, limit: i64) -> Result<Vec<Uuid>> {
        let mut schemes = Vec::new();
        let mut values = Vec::new();
        for ident in &probe.identifiers {
            if ident.property_id.is_deterministic() && !ident.value.trim().is_empty() {
                schemes.push(ident_type_parts(&ident.property_id)?.0);
                values.push(ident.value.clone());
            }
        }
        let code: Option<String> = probe
            .course_code
            .as_deref()
            .map(|c| c.chars().filter(|c| !c.is_whitespace()).collect::<String>())
            .filter(|c| !c.is_empty());
        if values.is_empty() && (code.is_none() || probe.provider_id.is_none()) {
            return Ok(Vec::new());
        }
        Ok(sqlx::query_scalar!(
            r#"SELECT c.id AS "id!"
               FROM UNNEST($1::text[], $2::text[]) AS probe(property_id, value)
               JOIN course_identifiers i
                 ON i.property_id = probe.property_id
                AND LOWER(BTRIM(NORMALIZE(i.value, NFKC)))
                    = LOWER(BTRIM(NORMALIZE(probe.value, NFKC)))
               JOIN courses c ON c.id = i.course_id
               WHERE c.deleted_at IS NULL
             UNION
             SELECT c.id FROM courses c
               WHERE c.deleted_at IS NULL AND c.provider_id = $3
                 AND UPPER(REGEXP_REPLACE(c.course_code, '\s', '', 'g')) = UPPER($4)
             LIMIT $5"#,
            &schemes,
            &values,
            probe.provider_id,
            code,
            limit,
        )
        .fetch_all(&self.db)
        .await?)
    }

    async fn ids_with_name(
        &self,
        name: &str,
        provider: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar!(
            "SELECT id FROM courses
             WHERE deleted_at IS NULL AND LOWER(name) = LOWER($1)
               AND ($2::uuid IS NULL OR provider_id = $2)
             ORDER BY id
             LIMIT $3",
            name,
            provider,
            limit,
        )
        .fetch_all(&self.db)
        .await?)
    }

    async fn update(&self, course: &Course) -> Result<Course> {
        // A deleted course is not found for an update, as for every read:
        // the row's `deleted_at` came from the request body, so a plain
        // `PUT` brought a deleted course back, and could stamp or move
        // `created_at` and `deleted_at` at will (SEC-B13). Both are the
        // server's, so they are taken from the stored row.
        let stored = match self.find_row(course.id).await? {
            Some(row) if row.deleted_at.is_none() => row,
            _ => return Err(crate::Error::NotFound),
        };
        let mut course = course.clone();
        course.created_at = stored.created_at;
        course.deleted_at = None;
        let course = &course;
        let mut txn = self.db.begin().await?;
        apply_course_update(&mut txn, course).await?;
        // Outbox row shares the update transaction (see `create`).
        self.enqueue_outbox(&mut txn, course, EventKind::Updated)
            .await?;
        txn.commit().await?;
        self.get_by_id(&course.id)
            .await?
            .ok_or(crate::Error::NotFound)
    }

    async fn soft_delete(&self, id: &Uuid) -> Result<()> {
        // An unknown or already-deleted course is not found. Deleting a
        // deleted one again would re-stamp `deleted_at`, losing when it was
        // really deleted, and emit a second `deleted` event (SEC-B12).
        match self.find_row(*id).await? {
            Some(row) if row.deleted_at.is_none() => {}
            _ => return Err(crate::Error::NotFound),
        }
        // Soft delete: flip `active` off and stamp `deleted_at` rather
        // than removing the row, preserving it for the audit trail.
        // The tombstone, its digests and, under the outbox transport, the
        // `deleted` outbox row commit atomically. The domain course is
        // reloaded (still visible pre-delete) to build that envelope.
        let old = if self.transport.is_outbox() {
            self.get_by_id(id).await?
        } else {
            None
        };
        let mut txn = self.db.begin().await?;
        mark_course_deleted(&mut txn, *id).await?;
        if let Some(old) = old.as_ref() {
            self.enqueue_outbox(&mut txn, old, EventKind::Deleted)
                .await?;
        }
        txn.commit().await?;
        Ok(())
    }

    async fn list(&self, limit: u64, offset: u64) -> Result<Vec<Course>> {
        let rows = sqlx::query_as!(
            CourseRow,
            "SELECT id, name, content_hash, content_hash_sha3, content_mac, description,
                    disambiguating_description, url, additional_type, audience, license,
                    typical_age_range, time_required, version, is_accessible_for_free,
                    educational_level, educational_use, learning_resource_type,
                    interactivity_type, course_code, number_of_credits,
                    total_historical_enrollment, status, active, provider_id,
                    created_at, updated_at, deleted_at
             FROM courses
             WHERE deleted_at IS NULL
             ORDER BY created_at DESC, id
             LIMIT $1 OFFSET $2",
            to_i64(limit),
            to_i64(offset),
        )
        .fetch_all(&self.db)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(self.hydrate(row).await?);
        }
        Ok(out)
    }

    async fn list_after(&self, after: Option<Uuid>, limit: u64) -> Result<Vec<Course>> {
        let rows = sqlx::query_as!(
            CourseRow,
            "SELECT id, name, content_hash, content_hash_sha3, content_mac, description,
                    disambiguating_description, url, additional_type, audience, license,
                    typical_age_range, time_required, version, is_accessible_for_free,
                    educational_level, educational_use, learning_resource_type,
                    interactivity_type, course_code, number_of_credits,
                    total_historical_enrollment, status, active, provider_id,
                    created_at, updated_at, deleted_at
             FROM courses
             WHERE deleted_at IS NULL AND ($1::uuid IS NULL OR id > $1)
             ORDER BY id
             LIMIT $2",
            after,
            to_i64(limit),
        )
        .fetch_all(&self.db)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(self.hydrate(row).await?);
        }
        Ok(out)
    }

    // ──────────── CourseInstance sub-resource ────────────

    async fn list_instances(&self, course_id: &Uuid) -> Result<Vec<CourseInstance>> {
        let rows = sqlx::query_as!(
            CourseInstanceRow,
            "SELECT id, course_id, name, course_mode, status, location, location_id,
                    maximum_attendee_capacity, enrolled_count, enrollment_opens,
                    enrollment_closes, schedule_start_date, schedule_end_date,
                    schedule_time_zone, schedule_recurrence, created_at, updated_at, deleted_at
             FROM course_instances
             WHERE course_id = $1 AND deleted_at IS NULL",
            course_id,
        )
        .fetch_all(&self.db)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(hydrate_instance(&self.db, row).await?);
        }
        // FR-10 — `schedule.start_date DESC NULLS LAST`. Sort in-memory
        // after hydration.
        out.sort_by_key(|b| std::cmp::Reverse(schedule_start(b)));
        Ok(out)
    }

    async fn get_instance(
        &self,
        course_id: &Uuid,
        instance_id: &Uuid,
    ) -> Result<Option<CourseInstance>> {
        let Some(row) = self.find_instance_row(*course_id, *instance_id).await? else {
            return Ok(None);
        };
        if row.deleted_at.is_some() {
            return Ok(None);
        }
        Ok(Some(hydrate_instance(&self.db, row).await?))
    }

    async fn create_instance(&self, instance: &CourseInstance) -> Result<CourseInstance> {
        let mut txn = self.db.begin().await?;
        // Hold the parent live while the row goes in: a merge moves the
        // instances it can see, so one inserted under a course being merged
        // away or deleted would be lost with it.
        let parent = sqlx::query_scalar!(
            "SELECT id FROM courses WHERE id = $1 AND deleted_at IS NULL FOR SHARE",
            instance.course_id,
        )
        .fetch_optional(&mut *txn)
        .await?;
        if parent.is_none() {
            return Err(crate::Error::NotFound);
        }
        insert_instance_row(&mut txn, &instance_row(instance, false)?).await?;
        insert_instance_collections(&mut txn, instance).await?;
        txn.commit().await?;
        self.get_instance(&instance.course_id, &instance.id)
            .await?
            .ok_or_else(|| crate::Error::Database("instance not found after insert".into()))
    }

    async fn update_instance(&self, instance: &CourseInstance) -> Result<CourseInstance> {
        let Some(row) = self
            .find_instance_row(instance.course_id, instance.id)
            .await?
        else {
            return Err(crate::Error::NotFound);
        };
        if row.deleted_at.is_some() {
            return Err(crate::Error::NotFound);
        }
        let mut txn = self.db.begin().await?;
        update_instance_row(&mut txn, &instance_row(instance, true)?).await?;
        delete_instance_collections(&mut txn, instance.id).await?;
        insert_instance_collections(&mut txn, instance).await?;
        txn.commit().await?;
        self.get_instance(&instance.course_id, &instance.id)
            .await?
            .ok_or(crate::Error::NotFound)
    }

    async fn soft_delete_instance(&self, course_id: &Uuid, instance_id: &Uuid) -> Result<()> {
        let row = self
            .find_instance_row(*course_id, *instance_id)
            .await?
            .ok_or(crate::Error::NotFound)?;
        if row.deleted_at.is_some() {
            return Err(crate::Error::NotFound);
        }
        let done = sqlx::query!(
            "UPDATE course_instances SET deleted_at = $3, updated_at = $3
             WHERE id = $1 AND course_id = $2 AND deleted_at IS NULL",
            row.id,
            row.course_id,
            Utc::now(),
        )
        .execute(&self.db)
        .await?;
        // Deleted, or moved to a survivor by a merge, since the check above.
        if done.rows_affected() == 0 {
            return Err(crate::Error::NotFound);
        }
        Ok(())
    }

    async fn merge(
        &self,
        main_id: &Uuid,
        duplicate_id: &Uuid,
        fold: &MergeFold<'_>,
    ) -> Result<MergeOutcome> {
        // The whole merge — the moved children, the survivor's rows, the
        // duplicate's soft delete, the history row and both outbox rows —
        // commits (or rolls back) under one transaction.
        let mut txn = self.db.begin().await?;

        // SEC-B5: lock both rows and check under the lock that both are
        // active. Otherwise two concurrent merges of one duplicate both
        // apply, and "B into A" racing "A into B" deletes both. The loser
        // gets `Conflict` (409) and writes nothing.
        lock_merge_participants(&mut txn, *main_id, *duplicate_id).await?;

        // Read both only now, so the fold cannot overwrite an edit
        // committed before the locks were taken (UPD-3).
        let main_before = read_course(&mut txn, *main_id)
            .await?
            .ok_or(crate::Error::NotFound)?;
        let duplicate = read_course(&mut txn, *duplicate_id)
            .await?
            .ok_or(crate::Error::NotFound)?;

        let moved = move_children(&mut txn, *duplicate_id, *main_id).await?;
        let (survivor, record) = fold(&main_before, &duplicate, &moved)?;

        // Apply the survivor's parent + child rows (shared with `update`).
        apply_course_update(&mut txn, &survivor).await?;

        // Soft-delete the duplicate (shared shape with `soft_delete`).
        mark_course_deleted(&mut txn, *duplicate_id).await?;

        insert_merge_record(&mut txn, &record).await?;

        // Durable event bus (Phase 2): a `Merged` outbox row for the
        // survivor (carrying the duplicate's pid via `merged_from`, so a
        // merge-repointing consumer can move edges off the duplicate) and a
        // `Deleted` outbox row for the duplicate — both inside this
        // transaction. A no-op under the memory transport.
        if self.transport.is_outbox() {
            OutboxInsert::for_merge(&survivor, duplicate_id)?
                .insert_on(&mut txn)
                .await?;
            OutboxInsert::for_event(&duplicate, EventKind::Deleted)?
                .insert_on(&mut txn)
                .await?;
        }

        let survivor = read_course(&mut txn, *main_id)
            .await?
            .ok_or(crate::Error::NotFound)?;
        txn.commit().await?;

        Ok(MergeOutcome {
            main_before,
            duplicate,
            survivor,
            record,
        })
    }

    async fn upsert_review_items(&self, items: &[NewReviewItem]) -> Result<Vec<ReviewQueueItem>> {
        let pending = enum_to_string(&ReviewStatus::Pending)?;
        let auto_merged = enum_to_string(&ReviewStatus::AutoMerged)?;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            // Normalize the pair order so (a, b) and (b, a) share one row
            // under the migration's plain `UNIQUE (course_id, candidate_id)`
            // constraint (T-27).
            let (course_id, candidate_id) = canonical_pair(item.course_id_a, item.course_id_b);
            let status = enum_to_string(&item.status)?;
            let evidence = item
                .evidence
                .as_ref()
                .map(serde_json::to_value)
                .transpose()
                .map_err(|e| crate::Error::Database(format!("serialise evidence: {e}")))?;
            // On conflict, refresh only the score-describing columns and
            // the evidence — the row's `id`, `reviewed_by`, and
            // `reviewed_at` are left untouched, and so is `status`, except
            // that a `Pending` row this scan auto-merged becomes
            // `AutoMerged`. A re-scan never clobbers a decided item.
            let row = sqlx::query_as!(
                ReviewQueueRow,
                "INSERT INTO course_match_scores
                     (id, course_id, candidate_id, match_score, match_quality, detection_method,
                      score_breakdown, evidence, status, reviewed_by, created_at, reviewed_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, NULL, $10, NULL)
                 ON CONFLICT (course_id, candidate_id) DO UPDATE SET
                     match_score = EXCLUDED.match_score,
                     match_quality = EXCLUDED.match_quality,
                     detection_method = EXCLUDED.detection_method,
                     score_breakdown = EXCLUDED.score_breakdown,
                     evidence = EXCLUDED.evidence,
                     status = CASE
                         WHEN course_match_scores.status = $11 AND EXCLUDED.status = $12
                         THEN EXCLUDED.status
                         ELSE course_match_scores.status
                     END
                 RETURNING id, course_id, candidate_id, match_score, match_quality,
                           detection_method, score_breakdown, evidence, status, reviewed_by,
                           created_at, reviewed_at",
                Uuid::new_v4(),
                course_id,
                candidate_id,
                item.match_score,
                item.match_quality,
                item.detection_method,
                item.score_breakdown,
                evidence,
                status,
                Utc::now(),
                pending,
                auto_merged,
            )
            .fetch_one(&self.db)
            .await?;
            out.push(review_row_to_item(row)?);
        }
        Ok(out)
    }

    async fn list_review_items(
        &self,
        status: Option<ReviewStatus>,
        offset: u64,
        limit: u64,
    ) -> Result<Vec<ReviewQueueItem>> {
        let status = status.as_ref().map(enum_to_string).transpose()?;
        let rows = sqlx::query_as!(
            ReviewQueueRow,
            "SELECT id, course_id, candidate_id, match_score, match_quality, detection_method,
                    score_breakdown, evidence, status, reviewed_by, created_at, reviewed_at
             FROM course_match_scores
             WHERE ($1::text IS NULL OR status = $1)
             ORDER BY created_at DESC, id ASC
             LIMIT $2 OFFSET $3",
            status,
            to_i64(limit),
            to_i64(offset),
        )
        .fetch_all(&self.db)
        .await?;
        rows.into_iter().map(review_row_to_item).collect()
    }

    async fn decide_review_item(
        &self,
        id: Uuid,
        status: ReviewStatus,
        reviewed_by: Option<&str>,
    ) -> Result<DecideOutcome> {
        // The transition guard is the `WHERE status = 'Pending'` filter on
        // this single UPDATE statement: it runs atomically in Postgres, so
        // concurrent decisions cannot double-apply — exactly one caller's
        // update matches a row, the rest affect zero rows.
        let done = sqlx::query!(
            "UPDATE course_match_scores
             SET status = $1, reviewed_by = $2, reviewed_at = $3
             WHERE id = $4 AND status = $5",
            enum_to_string(&status)?,
            reviewed_by,
            Utc::now(),
            id,
            enum_to_string(&ReviewStatus::Pending)?,
        )
        .execute(&self.db)
        .await?;

        if done.rows_affected() == 1 {
            let row = find_review_row(&self.db, id)
                .await?
                .ok_or(crate::Error::NotFound)?;
            return Ok(DecideOutcome::Decided(Box::new(review_row_to_item(row)?)));
        }

        // No row was affected: either the id doesn't exist, or it exists
        // but isn't `Pending`. Probe to tell the two apart.
        match find_review_row(&self.db, id).await? {
            Some(row) => Ok(DecideOutcome::AlreadyDecided(enum_from_string(
                &row.status,
            )?)),
            None => Ok(DecideOutcome::NotFound),
        }
    }
}

/// Read one `course_match_scores` row by id.
async fn find_review_row(db: &PgPool, id: Uuid) -> Result<Option<ReviewQueueRow>> {
    let row = sqlx::query_as!(
        ReviewQueueRow,
        "SELECT id, course_id, candidate_id, match_score, match_quality, detection_method,
                score_breakdown, evidence, status, reviewed_by, created_at, reviewed_at
         FROM course_match_scores
         WHERE id = $1",
        id,
    )
    .fetch_optional(db)
    .await?;
    Ok(row)
}

/// Map a stored `course_match_scores` row onto the wire
/// [`ReviewQueueItem`] shape (T-27).
fn review_row_to_item(row: ReviewQueueRow) -> Result<ReviewQueueItem> {
    Ok(ReviewQueueItem {
        id: row.id,
        course_id_a: row.course_id,
        course_id_b: row.candidate_id,
        match_score: row.match_score,
        match_quality: row.match_quality,
        detection_method: row.detection_method,
        score_breakdown: row.score_breakdown,
        evidence: row.evidence.and_then(|v| {
            serde_json::from_value(v)
                .inspect_err(|e| tracing::warn!(id = %row.id, "unreadable review evidence: {e}"))
                .ok()
        }),
        status: enum_from_string(&row.status)?,
        reviewed_by: row.reviewed_by,
        created_at: row.created_at,
        reviewed_at: row.reviewed_at,
    })
}

/// The rows `GET /api/records/verify` recomputes, most recently updated
/// first, soft-deleted ones included (the handler's reassembly skips
/// those).
///
/// # Errors
///
/// Returns an error if the query fails.
pub async fn rows_for_verification(db: &PgPool, limit: u64) -> Result<Vec<CourseRow>> {
    let rows = sqlx::query_as!(
        CourseRow,
        "SELECT id, name, content_hash, content_hash_sha3, content_mac, description,
                disambiguating_description, url, additional_type, audience, license,
                typical_age_range, time_required, version, is_accessible_for_free,
                educational_level, educational_use, learning_resource_type,
                interactivity_type, course_code, number_of_credits,
                total_historical_enrollment, status, active, provider_id,
                created_at, updated_at, deleted_at
         FROM courses
         ORDER BY updated_at DESC
         LIMIT $1",
        to_i64(limit),
    )
    .fetch_all(db)
    .await?;
    Ok(rows)
}

/// Lock a merge's two rows `FOR UPDATE`, in id order so two merges of the
/// same pair in opposite directions cannot deadlock, then require both to
/// be active. Returns [`crate::Error::Conflict`] when either was deleted
/// since the caller read it, and the caller's transaction then writes
/// nothing.
async fn lock_merge_participants(
    conn: &mut PgConnection,
    survivor_id: Uuid,
    duplicate_id: Uuid,
) -> Result<()> {
    let mut ids = [survivor_id, duplicate_id];
    ids.sort();
    for id in ids {
        sqlx::query_scalar!("SELECT id FROM courses WHERE id = $1 FOR UPDATE", id)
            .fetch_optional(&mut *conn)
            .await?;
    }
    let active = sqlx::query_scalar!(
        r#"SELECT count(*) AS "active!" FROM courses WHERE id = ANY($1) AND deleted_at IS NULL"#,
        &ids[..],
    )
    .fetch_one(&mut *conn)
    .await?;
    if active == 2 {
        Ok(())
    } else {
        Err(crate::Error::Conflict(format!(
            "course {survivor_id} or {duplicate_id} is no longer active (merged or deleted meanwhile)"
        )))
    }
}

/// Move the duplicate's sub-resource rows to the survivor on `conn` (FR-8,
/// UPD-5): its live instances, and its syllabus sections with their parent
/// links and positions as they are.
///
/// Neither table has a unique key beyond its own id, so a moved row cannot
/// collide with one the survivor holds: both stay. A deleted instance stays
/// with the deleted duplicate.
async fn move_children(
    conn: &mut PgConnection,
    duplicate_id: Uuid,
    main_id: Uuid,
) -> Result<MovedChildren> {
    let mut instances = sqlx::query_scalar!(
        "UPDATE course_instances SET course_id = $2, updated_at = $3
         WHERE course_id = $1 AND deleted_at IS NULL
         RETURNING id",
        duplicate_id,
        main_id,
        Utc::now(),
    )
    .fetch_all(&mut *conn)
    .await?;
    instances.sort();
    let mut syllabus_sections = sqlx::query_scalar!(
        "UPDATE syllabus_sections SET course_id = $2 WHERE course_id = $1 RETURNING id",
        duplicate_id,
        main_id,
    )
    .fetch_all(&mut *conn)
    .await?;
    syllabus_sections.sort();
    Ok(MovedChildren {
        instances,
        syllabus_sections,
    })
}

/// Insert a merge's `course_merge_records` row on `conn`, the merge's own
/// transaction, so a merge never commits without its history (UPD-3).
async fn insert_merge_record(conn: &mut PgConnection, rec: &MergeRecord) -> Result<()> {
    sqlx::query!(
        "INSERT INTO course_merge_records
             (id, main_course_id, duplicate_course_id, status, merged_by, merge_reason,
              match_score, transferred_data, merged_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        rec.id,
        rec.main_course_id,
        rec.duplicate_course_id,
        enum_to_string(&rec.status)?,
        rec.merged_by,
        rec.merge_reason,
        rec.match_score,
        rec.transferred_data,
        rec.merged_at,
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// Apply the merged `course`'s parent-row update + wholesale child-row
/// replacement on `conn`. Shared by [`CourseRepository::update`] and
/// [`CourseRepository::merge`]: rewrites every column of the `courses`
/// row (stamping `updated_at`; `created_at` is written from the course,
/// as it always was), then replaces the identifier / link / text-value /
/// credential child rows from the incoming course (PUT semantics). Runs
/// on the caller's connection/transaction so it shares that commit
/// boundary.
async fn apply_course_update(conn: &mut PgConnection, course: &Course) -> Result<()> {
    update_course_row(conn, &course_row(course, true)?).await?;
    // Child collections are replace-not-merge: delete the existing rows
    // then re-insert from the incoming course, so the persisted state
    // mirrors the request body exactly.
    sqlx::query!(
        "DELETE FROM course_identifiers WHERE course_id = $1",
        course.id
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!("DELETE FROM course_links WHERE course_id = $1", course.id)
        .execute(&mut *conn)
        .await?;
    delete_course_collections(conn, course.id).await?;
    insert_identifiers(conn, course.id, &course.identifiers).await?;
    insert_links(conn, course.id, &course.links).await?;
    insert_course_collections(conn, course).await?;
    // Digests over the record as stored, in the caller's transaction
    // (INT-V1). `update` and `merge` (the survivor) both come through here.
    stamp_digests(conn, course.id).await
}

/// Soft-delete one course on `conn`: flip `active` off, stamp `deleted_at`
/// / `updated_at`, and re-stamp the digests over the deleted record, so
/// verification can still check it (AUD-C12). The caller supplies a
/// transaction. Shared by `soft_delete` and `merge`.
async fn mark_course_deleted(conn: &mut PgConnection, id: Uuid) -> Result<()> {
    let now = Utc::now();
    let done = sqlx::query!(
        "UPDATE courses SET active = false, deleted_at = $2, updated_at = $2
         WHERE id = $1 AND deleted_at IS NULL",
        id,
        now,
    )
    .execute(&mut *conn)
    .await?;
    // Deleted or merged away since the caller's check: the first deletion
    // time stands (UPD-3).
    if done.rows_affected() == 0 {
        return Err(crate::Error::NotFound);
    }
    stamp_digests(conn, id).await
}

/// Pull an instance's schedule start date for FR-10 in-memory sorting.
fn schedule_start(i: &CourseInstance) -> Option<chrono::DateTime<chrono::Utc>> {
    i.schedule.as_ref().and_then(|s| s.start_date)
}

// ────────────────── Domain ↔ DB conversion ──────────────────

/// Build the full `courses` row from a domain [`Course`]. On update,
/// `updated_at` is stamped to now; on insert the course's own timestamp is
/// kept.
fn course_row(course: &Course, is_update: bool) -> Result<CourseRow> {
    let now = Utc::now();
    // No digests here. They cover the record as stored, which only exists
    // once the row and its children are written, so the write path stamps
    // them afterwards in the same transaction (`stamp_digests`, INT-V1).
    Ok(CourseRow {
        id: course.id,
        content_hash: None,
        content_hash_sha3: None,
        content_mac: None,
        name: course.name.clone(),
        description: course.description.clone(),
        disambiguating_description: course.disambiguating_description.clone(),
        url: course.url.clone(),
        additional_type: course.additional_type.clone(),
        audience: course.audience.clone(),
        license: course.license.clone(),
        typical_age_range: course.typical_age_range.clone(),
        time_required: course.time_required.clone(),
        version: course.version.clone(),
        is_accessible_for_free: course.is_accessible_for_free,
        educational_level: course
            .educational_level
            .as_ref()
            .map(enum_to_string)
            .transpose()?,
        educational_use: course.educational_use.clone(),
        learning_resource_type: course
            .learning_resource_type
            .as_ref()
            .map(enum_to_string)
            .transpose()?,
        interactivity_type: course
            .interactivity_type
            .as_ref()
            .map(enum_to_string)
            .transpose()?,
        course_code: course.course_code.clone(),
        number_of_credits: course
            .number_of_credits
            .map(|v| i32::try_from(v).unwrap_or(i32::MAX)),
        total_historical_enrollment: course
            .total_historical_enrollment
            .map(|v| i64::try_from(v).unwrap_or(i64::MAX)),
        status: enum_to_string(&course.status)?,
        active: course.active,
        provider_id: course.provider_id,
        created_at: course.created_at,
        updated_at: if is_update { now } else { course.updated_at },
        deleted_at: course.deleted_at,
    })
}

/// `INSERT` one whole `courses` row.
async fn insert_course_row(conn: &mut PgConnection, row: &CourseRow) -> Result<()> {
    sqlx::query!(
        "INSERT INTO courses (
             id, name, content_hash, content_hash_sha3, content_mac, description,
             disambiguating_description, url, additional_type, audience, license,
             typical_age_range, time_required, version, is_accessible_for_free,
             educational_level, educational_use, learning_resource_type,
             interactivity_type, course_code, number_of_credits,
             total_historical_enrollment, status, active, provider_id,
             created_at, updated_at, deleted_at
         ) VALUES (
             $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
             $18, $19, $20, $21, $22, $23, $24, $25, $26, $27, $28
         )",
        row.id,
        row.name,
        row.content_hash,
        row.content_hash_sha3,
        row.content_mac,
        row.description,
        row.disambiguating_description,
        row.url,
        row.additional_type,
        row.audience,
        row.license,
        row.typical_age_range,
        row.time_required,
        row.version,
        row.is_accessible_for_free,
        row.educational_level,
        row.educational_use,
        row.learning_resource_type,
        row.interactivity_type,
        row.course_code,
        row.number_of_credits,
        row.total_historical_enrollment,
        row.status,
        row.active,
        row.provider_id,
        row.created_at,
        row.updated_at,
        row.deleted_at,
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// `UPDATE` every column of one `courses` row except `id`, `created_at`
/// included, exactly as the ORM's full-row update did.
async fn update_course_row(conn: &mut PgConnection, row: &CourseRow) -> Result<()> {
    let done = sqlx::query!(
        "UPDATE courses SET
             name = $2, content_hash = $3, content_hash_sha3 = $4, content_mac = $5,
             description = $6, disambiguating_description = $7, url = $8,
             additional_type = $9, audience = $10, license = $11, typical_age_range = $12,
             time_required = $13, version = $14, is_accessible_for_free = $15,
             educational_level = $16, educational_use = $17, learning_resource_type = $18,
             interactivity_type = $19, course_code = $20, number_of_credits = $21,
             total_historical_enrollment = $22, status = $23, active = $24,
             provider_id = $25, created_at = $26, updated_at = $27, deleted_at = $28
         WHERE id = $1 AND deleted_at IS NULL",
        row.id,
        row.name,
        row.content_hash,
        row.content_hash_sha3,
        row.content_mac,
        row.description,
        row.disambiguating_description,
        row.url,
        row.additional_type,
        row.audience,
        row.license,
        row.typical_age_range,
        row.time_required,
        row.version,
        row.is_accessible_for_free,
        row.educational_level,
        row.educational_use,
        row.learning_resource_type,
        row.interactivity_type,
        row.course_code,
        row.number_of_credits,
        row.total_historical_enrollment,
        row.status,
        row.active,
        row.provider_id,
        row.created_at,
        row.updated_at,
        row.deleted_at,
    )
    .execute(conn)
    .await?;
    // The caller's liveness check ran before its transaction. A course
    // deleted or merged away since then is not found, rather than brought
    // back by the `deleted_at` written above.
    if done.rows_affected() == 0 {
        return Err(crate::Error::NotFound);
    }
    Ok(())
}

/// The course string-list fields, as `(field tag, &Vec<String>)` pairs, so
/// `course_text_values` rows can be written/read uniformly.
fn course_text_fields(course: &Course) -> [(&'static str, &Vec<String>); 12] {
    [
        ("alternate_name", &course.alternate_names),
        ("image", &course.image),
        ("same_as", &course.same_as),
        ("keyword", &course.keywords),
        ("about", &course.about),
        ("in_language", &course.in_language),
        ("teaches", &course.teaches),
        ("assesses", &course.assesses),
        ("competency_required", &course.competency_required),
        ("course_prerequisite", &course.course_prerequisites),
        ("available_language", &course.available_language),
        ("financial_aid_eligible", &course.financial_aid_eligible),
    ]
}

/// Insert the `course_text_values` + `course_credentials` rows for `course`.
async fn insert_course_collections(conn: &mut PgConnection, course: &Course) -> Result<()> {
    for (field, values) in course_text_fields(course) {
        for (i, value) in values.iter().enumerate() {
            sqlx::query!(
                "INSERT INTO course_text_values (id, course_id, field, value, position)
                 VALUES ($1, $2, $3, $4, $5)",
                Uuid::new_v4(),
                course.id,
                field,
                value,
                position(i),
            )
            .execute(&mut *conn)
            .await?;
        }
    }
    if let Some(cred) = &course.educational_credential_awarded {
        insert_credential(conn, course.id, "educational", cred).await?;
    }
    if let Some(cred) = &course.occupational_credential_awarded {
        insert_credential(conn, course.id, "occupational", cred).await?;
    }
    Ok(())
}

/// Insert one credential row in the given `role`.
async fn insert_credential(
    conn: &mut PgConnection,
    course_id: Uuid,
    role: &str,
    cred: &crate::models::EducationalCredential,
) -> Result<()> {
    sqlx::query!(
        "INSERT INTO course_credentials
             (id, course_id, role, name, category, educational_level, recognized_by, url)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        Uuid::new_v4(),
        course_id,
        role,
        cred.name,
        cred.category.as_ref().map(enum_to_string).transpose()?,
        cred.educational_level,
        cred.recognized_by,
        cred.url,
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// Delete the `course_text_values` + `course_credentials` rows for a course.
async fn delete_course_collections(conn: &mut PgConnection, course_id: Uuid) -> Result<()> {
    sqlx::query!(
        "DELETE FROM course_text_values WHERE course_id = $1",
        course_id
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "DELETE FROM course_credentials WHERE course_id = $1",
        course_id
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Load the `course_text_values` + `course_credentials` rows for a course.
async fn load_course_collections(
    conn: &mut PgConnection,
    course_id: Uuid,
) -> Result<(Vec<CourseTextValueRow>, Vec<CourseCredentialRow>)> {
    let text_values = sqlx::query_as!(
        CourseTextValueRow,
        "SELECT field, value FROM course_text_values WHERE course_id = $1 ORDER BY position",
        course_id,
    )
    .fetch_all(&mut *conn)
    .await?;
    let credentials = sqlx::query_as!(
        CourseCredentialRow,
        "SELECT role, name, category, educational_level, recognized_by, url
         FROM course_credentials
         WHERE course_id = $1",
        course_id,
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok((text_values, credentials))
}

/// Collect the values of one tagged field from loaded text-value rows.
fn texts(rows: &[CourseTextValueRow], field: &str) -> Vec<String> {
    rows.iter()
        .filter(|r| r.field == field)
        .map(|r| r.value.clone())
        .collect()
}

/// Reconstruct an [`EducationalCredential`] from a row, or `None`.
fn credential_of(
    rows: &[CourseCredentialRow],
    role: &str,
) -> Result<Option<crate::models::EducationalCredential>> {
    rows.iter()
        .find(|r| r.role == role)
        .map(|r| {
            Ok(crate::models::EducationalCredential {
                name: r.name.clone(),
                category: r.category.as_deref().map(enum_from_string).transpose()?,
                educational_level: r.educational_level.clone(),
                recognized_by: r.recognized_by.clone(),
                url: r.url.clone(),
            })
        })
        .transpose()
}

/// Reconstruct a domain [`Course`] from its `courses` row plus the
/// child identifier/link/text-value/credential collections.
/// Sub-resources (`syllabus_sections`, `instances`) are left empty —
/// they load via their own endpoints.
fn hydrate_course(
    row: CourseRow,
    identifiers: Vec<CourseIdentifier>,
    links: Vec<CourseLink>,
    text_values: &[CourseTextValueRow],
    credentials: &[CourseCredentialRow],
) -> Result<Course> {
    Ok(Course {
        id: row.id,
        name: row.name,
        alternate_names: texts(text_values, "alternate_name"),
        description: row.description,
        disambiguating_description: row.disambiguating_description,
        url: row.url,
        image: texts(text_values, "image"),
        same_as: texts(text_values, "same_as"),
        keywords: texts(text_values, "keyword"),
        identifiers,
        additional_type: row.additional_type,
        active: row.active,
        about: texts(text_values, "about"),
        audience: row.audience,
        in_language: texts(text_values, "in_language"),
        license: row.license,
        typical_age_range: row.typical_age_range,
        time_required: row.time_required,
        version: row.version,
        is_accessible_for_free: row.is_accessible_for_free,
        teaches: texts(text_values, "teaches"),
        assesses: texts(text_values, "assesses"),
        competency_required: texts(text_values, "competency_required"),
        educational_level: row
            .educational_level
            .as_deref()
            .map(enum_from_string::<EducationalLevel>)
            .transpose()?,
        educational_use: row.educational_use,
        learning_resource_type: row
            .learning_resource_type
            .as_deref()
            .map(enum_from_string::<LearningResourceType>)
            .transpose()?,
        interactivity_type: row
            .interactivity_type
            .as_deref()
            .map(enum_from_string::<InteractivityType>)
            .transpose()?,
        course_code: row.course_code,
        number_of_credits: row.number_of_credits.map(|v| u32::try_from(v).unwrap_or(0)),
        course_prerequisites: texts(text_values, "course_prerequisite"),
        available_language: texts(text_values, "available_language"),
        financial_aid_eligible: texts(text_values, "financial_aid_eligible"),
        educational_credential_awarded: credential_of(credentials, "educational")?,
        occupational_credential_awarded: credential_of(credentials, "occupational")?,
        total_historical_enrollment: row
            .total_historical_enrollment
            .map(|v| u64::try_from(v).unwrap_or(0)),
        syllabus_sections: vec![],
        instances: vec![],
        status: enum_from_string::<CourseStatus>(&row.status)?,
        links,
        provider_id: row.provider_id,
        deleted_at: row.deleted_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

// ────────────────── Instance round-trip ──────────────────

/// Build the full `course_instances` row from a domain
/// [`CourseInstance`], flattening its schedule onto the row. On update,
/// `updated_at` is stamped to now; on insert the instance's own timestamp
/// is kept. `deleted_at` is always written `NULL`.
fn instance_row(i: &CourseInstance, is_update: bool) -> Result<CourseInstanceRow> {
    let now = Utc::now();
    let sched = i.schedule.as_ref();
    Ok(CourseInstanceRow {
        id: i.id,
        course_id: i.course_id,
        name: i.name.clone(),
        course_mode: i.course_mode.as_ref().map(enum_to_string).transpose()?,
        status: enum_to_string(&i.status)?,
        location: i.location.clone(),
        location_id: i.location_id,
        maximum_attendee_capacity: i
            .maximum_attendee_capacity
            .map(|v| i32::try_from(v).unwrap_or(i32::MAX)),
        enrolled_count: i
            .enrolled_count
            .map(|v| i32::try_from(v).unwrap_or(i32::MAX)),
        enrollment_opens: i.enrollment_opens,
        enrollment_closes: i.enrollment_closes,
        schedule_start_date: sched.and_then(|s| s.start_date),
        schedule_end_date: sched.and_then(|s| s.end_date),
        schedule_time_zone: sched.and_then(|s| s.time_zone.clone()),
        schedule_recurrence: sched.and_then(|s| s.recurrence.clone()),
        created_at: i.created_at,
        updated_at: if is_update { now } else { i.updated_at },
        deleted_at: None,
    })
}

/// `INSERT` one whole `course_instances` row.
async fn insert_instance_row(conn: &mut PgConnection, row: &CourseInstanceRow) -> Result<()> {
    sqlx::query!(
        "INSERT INTO course_instances (
             id, course_id, name, course_mode, status, location, location_id,
             maximum_attendee_capacity, enrolled_count, enrollment_opens, enrollment_closes,
             schedule_start_date, schedule_end_date, schedule_time_zone, schedule_recurrence,
             created_at, updated_at, deleted_at
         ) VALUES (
             $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18
         )",
        row.id,
        row.course_id,
        row.name,
        row.course_mode,
        row.status,
        row.location,
        row.location_id,
        row.maximum_attendee_capacity,
        row.enrolled_count,
        row.enrollment_opens,
        row.enrollment_closes,
        row.schedule_start_date,
        row.schedule_end_date,
        row.schedule_time_zone,
        row.schedule_recurrence,
        row.created_at,
        row.updated_at,
        row.deleted_at,
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// `UPDATE` every column of one live `course_instances` row except `id`
/// and `course_id`, `created_at` included. A row a merge has moved to
/// another course no longer matches, so it is not taken back.
async fn update_instance_row(conn: &mut PgConnection, row: &CourseInstanceRow) -> Result<()> {
    let done = sqlx::query!(
        "UPDATE course_instances SET
             name = $3, course_mode = $4, status = $5, location = $6,
             location_id = $7, maximum_attendee_capacity = $8, enrolled_count = $9,
             enrollment_opens = $10, enrollment_closes = $11, schedule_start_date = $12,
             schedule_end_date = $13, schedule_time_zone = $14, schedule_recurrence = $15,
             created_at = $16, updated_at = $17, deleted_at = $18
         WHERE id = $1 AND course_id = $2 AND deleted_at IS NULL",
        row.id,
        row.course_id,
        row.name,
        row.course_mode,
        row.status,
        row.location,
        row.location_id,
        row.maximum_attendee_capacity,
        row.enrolled_count,
        row.enrollment_opens,
        row.enrollment_closes,
        row.schedule_start_date,
        row.schedule_end_date,
        row.schedule_time_zone,
        row.schedule_recurrence,
        row.created_at,
        row.updated_at,
        row.deleted_at,
    )
    .execute(conn)
    .await?;
    // Deleted since the caller's check, as in `update_course_row`.
    if done.rows_affected() == 0 {
        return Err(crate::Error::NotFound);
    }
    Ok(())
}

/// Insert an instance's normalized child collections (languages,
/// instructors, sessions) on connection `conn`.
async fn insert_instance_collections(conn: &mut PgConnection, i: &CourseInstance) -> Result<()> {
    for (idx, lang) in i.in_language.iter().enumerate() {
        sqlx::query!(
            "INSERT INTO course_instance_languages (id, instance_id, language, position)
             VALUES ($1, $2, $3, $4)",
            Uuid::new_v4(),
            i.id,
            lang,
            position(idx),
        )
        .execute(&mut *conn)
        .await?;
    }
    // Instructor ids and names are parallel lists in the domain model; emit
    // one row per position, carrying whichever of (id, name) is present.
    let n = i.instructor_ids.len().max(i.instructor_names.len());
    for idx in 0..n {
        sqlx::query!(
            "INSERT INTO course_instance_instructors
                 (id, instance_id, instructor_id, instructor_name, position)
             VALUES ($1, $2, $3, $4, $5)",
            Uuid::new_v4(),
            i.id,
            i.instructor_ids.get(idx).copied(),
            i.instructor_names.get(idx),
            position(idx),
        )
        .execute(&mut *conn)
        .await?;
    }
    if let Some(s) = &i.schedule {
        for (idx, session) in s.sessions.iter().enumerate() {
            sqlx::query!(
                "INSERT INTO course_instance_sessions
                     (id, instance_id, start_at, end_at, label, position)
                 VALUES ($1, $2, $3, $4, $5, $6)",
                Uuid::new_v4(),
                i.id,
                session.start,
                session.end,
                session.label,
                position(idx),
            )
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(())
}

/// Delete an instance's normalized child collections on connection `conn`.
async fn delete_instance_collections(conn: &mut PgConnection, instance_id: Uuid) -> Result<()> {
    sqlx::query!(
        "DELETE FROM course_instance_languages WHERE instance_id = $1",
        instance_id
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "DELETE FROM course_instance_instructors WHERE instance_id = $1",
        instance_id
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "DELETE FROM course_instance_sessions WHERE instance_id = $1",
        instance_id
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Reconstruct a domain [`CourseInstance`] from its row plus its child
/// collections, widening the stored `i32` counts back to `u32`.
async fn hydrate_instance(db: &PgPool, row: CourseInstanceRow) -> Result<CourseInstance> {
    let id = row.id;

    let in_language = sqlx::query_scalar!(
        "SELECT language FROM course_instance_languages WHERE instance_id = $1 ORDER BY position",
        id,
    )
    .fetch_all(db)
    .await?;

    let inst_rows = sqlx::query!(
        "SELECT instructor_id, instructor_name
         FROM course_instance_instructors
         WHERE instance_id = $1
         ORDER BY position",
        id,
    )
    .fetch_all(db)
    .await?;
    let instructor_ids = inst_rows.iter().filter_map(|r| r.instructor_id).collect();
    let instructor_names = inst_rows
        .into_iter()
        .filter_map(|r| r.instructor_name)
        .collect();

    let sessions: Vec<crate::models::course_instance::Session> = sqlx::query!(
        "SELECT start_at, end_at, label
         FROM course_instance_sessions
         WHERE instance_id = $1
         ORDER BY position",
        id,
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|s| crate::models::course_instance::Session {
        start: s.start_at,
        end: s.end_at,
        label: s.label,
    })
    .collect();

    let has_schedule = row.schedule_start_date.is_some()
        || row.schedule_end_date.is_some()
        || row.schedule_time_zone.is_some()
        || row.schedule_recurrence.is_some()
        || !sessions.is_empty();
    let schedule = has_schedule.then(|| Schedule {
        start_date: row.schedule_start_date,
        end_date: row.schedule_end_date,
        time_zone: row.schedule_time_zone.clone(),
        recurrence: row.schedule_recurrence.clone(),
        sessions,
    });

    Ok(CourseInstance {
        id: row.id,
        course_id: row.course_id,
        name: row.name,
        course_mode: row
            .course_mode
            .as_deref()
            .map(enum_from_string::<CourseMode>)
            .transpose()?,
        status: enum_from_string::<CourseInstanceStatus>(&row.status)?,
        in_language,
        location: row.location,
        location_id: row.location_id,
        instructor_ids,
        instructor_names,
        maximum_attendee_capacity: row
            .maximum_attendee_capacity
            .map(|v| u32::try_from(v).unwrap_or(0)),
        enrolled_count: row.enrolled_count.map(|v| u32::try_from(v).unwrap_or(0)),
        enrollment_opens: row.enrollment_opens,
        enrollment_closes: row.enrollment_closes,
        schedule,
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

// ────────────────── Child-table round-trip ──────────────────

/// Insert each [`CourseIdentifier`] as a `course_identifiers` child row
/// under `course_id`, on the caller's connection so it runs inside a
/// transaction.
async fn insert_identifiers(
    conn: &mut PgConnection,
    course_id: Uuid,
    identifiers: &[CourseIdentifier],
) -> Result<()> {
    for (i, ident) in identifiers.iter().enumerate() {
        let (property_id, custom_label) = ident_type_parts(&ident.property_id)?;
        sqlx::query!(
            "INSERT INTO course_identifiers
                 (id, course_id, property_id, custom_label, value, name, url, position, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            Uuid::new_v4(),
            course_id,
            property_id,
            custom_label,
            ident.value,
            ident.name,
            ident.url,
            position(i),
            Utc::now(),
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Split a course [`IdentifierType`] into its `(tag, custom_label)` columns.
/// Non-`Custom` variants use the serde string tag; `Custom(s)` stores the
/// literal tag `"Custom"` with the label in `custom_label`.
fn ident_type_parts(t: &IdentifierType) -> Result<(String, Option<String>)> {
    match t {
        IdentifierType::Custom(label) => Ok(("Custom".to_string(), Some(label.clone()))),
        other => Ok((enum_to_string(other)?, None)),
    }
}

/// Inverse of [`ident_type_parts`].
fn parse_ident_type(tag: &str, custom_label: Option<String>) -> Result<IdentifierType> {
    if tag == "Custom" {
        Ok(IdentifierType::Custom(custom_label.unwrap_or_default()))
    } else {
        enum_from_string::<IdentifierType>(tag)
    }
}

/// Insert each [`CourseLink`] as a `course_links` child row under
/// `course_id`, on the caller's connection so it runs in a transaction.
async fn insert_links(
    conn: &mut PgConnection,
    course_id: Uuid,
    links: &[CourseLink],
) -> Result<()> {
    for link in links {
        sqlx::query!(
            "INSERT INTO course_links (id, course_id, other_course_id, link_type, created_at)
             VALUES ($1, $2, $3, $4, $5)",
            Uuid::new_v4(),
            course_id,
            link.other_course_id,
            enum_to_string(&link.link_type)?,
            Utc::now(),
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Load and deserialise all `course_identifiers` rows for `course_id`.
async fn load_identifiers(
    conn: &mut PgConnection,
    course_id: Uuid,
) -> Result<Vec<CourseIdentifier>> {
    sqlx::query!(
        "SELECT property_id, custom_label, value, name, url
         FROM course_identifiers
         WHERE course_id = $1
         ORDER BY position",
        course_id,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|r| {
        Ok(CourseIdentifier {
            property_id: parse_ident_type(&r.property_id, r.custom_label)?,
            value: r.value,
            name: r.name,
            url: r.url,
        })
    })
    .collect()
}

/// Load and deserialise all `course_links` rows for `course_id`, in the
/// order they were written. The order is explicit because the record
/// digest covers the assembled course, links included: an unordered read
/// may return the rows in a different order later than it did when the
/// digest was stamped, and the record would then fail verification.
async fn load_links(conn: &mut PgConnection, course_id: Uuid) -> Result<Vec<CourseLink>> {
    sqlx::query!(
        "SELECT other_course_id, link_type FROM course_links WHERE course_id = $1
         ORDER BY created_at, id",
        course_id,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|r| {
        Ok(CourseLink {
            other_course_id: r.other_course_id,
            link_type: enum_from_string::<LinkType>(&r.link_type)?,
        })
    })
    .collect()
}

// ────────────────── Helpers ──────────────────

/// A list index as the `INTEGER` `position` column.
fn position(i: usize) -> i32 {
    i32::try_from(i).unwrap_or(i32::MAX)
}

/// A `LIMIT` / `OFFSET` bound: Postgres takes `BIGINT`, the callers count
/// in `u64`.
fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Serialise a string-valued enum to its bare string form (used for
/// `status`-style columns stored as `TEXT` rather than JSONB).
fn enum_to_string<T: Serialize>(v: &T) -> Result<String> {
    let json = serde_json::to_value(v).map_err(|e| crate::Error::Database(e.to_string()))?;
    json.as_str()
        .map(std::string::ToString::to_string)
        .ok_or_else(|| crate::Error::Database("enum did not serialise to a string".into()))
}

/// Inverse of [`enum_to_string`]: parse a bare string back into a
/// string-valued enum `T`.
fn enum_from_string<T: for<'de> Deserialize<'de>>(s: &str) -> Result<T> {
    serde_json::from_value(serde_json::Value::String(s.to_string()))
        .map_err(|e| crate::Error::Database(e.to_string()))
}

/// Ids of the courses that belong in the search index (every one not
/// deleted), in id order, `limit` of them after `after`.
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
        "SELECT id FROM courses
         WHERE deleted_at IS NULL AND ($1::uuid IS NULL OR id > $1)
         ORDER BY id LIMIT $2",
        after,
        limit,
    )
    .fetch_all(db)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::CourseStatus;

    /// Every `CourseStatus` survives an enum→string→enum round-trip.
    #[test]
    fn course_status_round_trips_through_string() {
        for status in [
            CourseStatus::Draft,
            CourseStatus::Published,
            CourseStatus::Archived,
            CourseStatus::Retired,
        ] {
            let s = enum_to_string(&status).unwrap();
            let back: CourseStatus = enum_from_string(&s).unwrap();
            assert_eq!(status, back, "{s} did not round-trip");
        }
    }

    /// Every `LinkType` survives an enum→string→enum round-trip.
    #[test]
    fn link_type_round_trips_through_string() {
        for lt in [
            LinkType::Replaces,
            LinkType::ReplacedBy,
            LinkType::Seealso,
            LinkType::Prerequisite,
            LinkType::Successor,
        ] {
            let s = enum_to_string(&lt).unwrap();
            let back: LinkType = enum_from_string(&s).unwrap();
            assert_eq!(lt, back, "{s} did not round-trip");
        }
    }

    /// `course_row` copies scalar fields onto the `courses` row.
    #[test]
    fn course_row_carries_all_scalar_fields() {
        let mut course = Course::new("Intro to CS");
        course.course_code = Some("CS101".into());
        course.number_of_credits = Some(3);
        course.educational_level = Some(EducationalLevel::Undergraduate);
        course.keywords = vec!["programming".into(), "algorithms".into()];
        let row = course_row(&course, false).unwrap();
        assert!(matches!(row.name, ref n if n == "Intro to CS"));
        assert!(matches!(row.course_code, Some(ref c) if c == "CS101"));
        assert!(matches!(row.number_of_credits, Some(3)));
        assert!(matches!(row.status, ref s if s == "published"));
    }
}

/// Minimal projection of a `courses` row used by [`search_changes_after`]
/// to decide whether a replica should upsert or delete the document in
/// its local Tantivy index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchChangeRow {
    /// Course identifier.
    pub id: Uuid,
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
        "UPDATE course_search_changes
         SET change_xid = pg_current_xact_id()::text::bigint
         WHERE change_xid >= pg_snapshot_xmax(pg_current_snapshot())::text::bigint"
    )
    .execute(db)
    .await?;
    Ok(done.rows_affected())
}

/// Return up to `limit` `courses` rows after the `(change_xid, id)` pair `after` and below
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
        "SELECT p.id, c.change_xid, (p.deleted_at IS NOT NULL) AS \"is_deleted!\"
         FROM course_search_changes c
         JOIN courses p ON p.id = c.course_id
         WHERE (c.change_xid, c.course_id) > ($1, $2) AND c.change_xid < $3
         ORDER BY c.change_xid, c.course_id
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
           FROM course_search_changes c
           JOIN courses p ON p.id = c.course_id
           WHERE (c.change_xid, c.course_id) > ($1, $2)
             AND NOT EXISTS (
                 SELECT 1 FROM unnest($3::uuid[], $4::bigint[]) AS a(id, xid)
                 WHERE a.id = c.course_id AND a.xid = c.change_xid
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
mod outbox_atomicity_tests {
    use super::{CourseRepository, MovedChildren, PgCourseRepository};
    use crate::db::outbox;
    use crate::models::{Course, MergeRecord, MergeStatus};
    use crate::streaming::EventTransport;

    async fn connect() -> sqlx::PgPool {
        let url = std::env::var("DB_URL").expect("DB_URL must be set for DB tests");
        sqlx::PgPool::connect(&url)
            .await
            .expect("connect to DB_URL")
    }

    /// A fold that renames the survivor, to show whether it was written.
    #[allow(clippy::unnecessary_wraps)] // the shape of a `MergeFold`
    fn rename(
        main: &Course,
        duplicate: &Course,
        _: &MovedChildren,
    ) -> crate::Result<(Course, MergeRecord)> {
        let mut merged = main.clone();
        merged.name = format!("{}, merged", main.name);
        let record = MergeRecord {
            id: uuid::Uuid::new_v4(),
            main_course_id: main.id,
            duplicate_course_id: duplicate.id,
            status: MergeStatus::Completed,
            merged_by: None,
            merge_reason: None,
            match_score: None,
            transferred_data: None,
            merged_at: chrono::Utc::now(),
        };
        Ok((merged, record))
    }

    /// Create writes a `created` outbox row in the same transaction as the
    /// entity insert (under the outbox transport).
    #[tokio::test]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn create_enqueues_a_created_outbox_row() {
        let db = connect().await;
        let repo = PgCourseRepository::new(db.clone()).with_transport(EventTransport::Outbox);

        let course = repo.create(&Course::new("Intro to CS")).await.unwrap();

        let rows = outbox::rows_for(&db, course.id, "created").await.unwrap();
        assert_eq!(rows.len(), 1, "one created outbox row for the new course");
    }

    /// Merge writes, in one transaction: a `merged` outbox row for the
    /// survivor carrying the duplicate's pid in `merged_from`, plus a
    /// `deleted` outbox row for the duplicate.
    #[tokio::test]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn merge_enqueues_merged_with_merged_from_and_deleted() {
        let db = connect().await;
        let repo = PgCourseRepository::new(db.clone()).with_transport(EventTransport::Outbox);

        let survivor = repo.create(&Course::new("Survivor")).await.unwrap();
        let duplicate = repo.create(&Course::new("Duplicate")).await.unwrap();

        let merged = repo
            .merge(&survivor.id, &duplicate.id, &rename)
            .await
            .unwrap();
        assert_eq!(merged.survivor.id, survivor.id);

        // Survivor: exactly one `merged` row, carrying the duplicate pid.
        let merged_rows = outbox::rows_for(&db, survivor.id, "merged").await.unwrap();
        assert_eq!(merged_rows.len(), 1, "one merged outbox row for survivor");
        assert_eq!(
            merged_rows[0].payload["merged_from"],
            serde_json::json!(duplicate.id.to_string()),
            "merged row carries the duplicate's pid"
        );

        // Duplicate: a `deleted` row.
        let deleted_rows = outbox::rows_for(&db, duplicate.id, "deleted")
            .await
            .unwrap();
        assert_eq!(
            deleted_rows.len(),
            1,
            "one deleted outbox row for duplicate"
        );
    }

    /// SEC-B5: a merge locks both rows and rechecks them under the lock.
    /// Here another transaction is soft-deleting the duplicate and holds
    /// its row; the merge waits for it, then finds the duplicate gone and
    /// answers `Conflict` without writing the survivor.
    #[tokio::test]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn a_merge_waits_for_a_concurrent_delete_and_then_refuses() {
        let db = connect().await;
        let repo = PgCourseRepository::new(db.clone());
        let survivor = repo.create(&Course::new("Race Survivor")).await.unwrap();
        let duplicate = repo.create(&Course::new("Race Duplicate")).await.unwrap();

        let mut other = db.begin().await.unwrap();
        super::mark_course_deleted(&mut other, duplicate.id)
            .await
            .unwrap();

        let merger = PgCourseRepository::new(db.clone());
        let (main_id, dup_id) = (survivor.id, duplicate.id);
        let merge = tokio::spawn(async move { merger.merge(&main_id, &dup_id, &rename).await });

        // Wait, up to ten seconds, until Postgres reports a backend waiting
        // on a lock held by `other`.
        let mut blocked = false;
        for _ in 0..200 {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .fetch_one(&db)
            .await
            .unwrap();
            if waiting > 0 {
                blocked = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        other.commit().await.unwrap();

        let result = merge.await.unwrap();
        assert!(
            blocked,
            "the merge never waited on the duplicate's row lock"
        );
        assert!(
            matches!(result, Err(crate::Error::Conflict(_))),
            "expected Conflict, got {result:?}"
        );
        let stored = repo.get_by_id(&survivor.id).await.unwrap().unwrap();
        assert_eq!(stored.name, "Race Survivor", "the survivor was not written");
    }
}
