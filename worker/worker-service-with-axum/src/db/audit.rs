//! HIPAA-style audit logging into the `audit_log` table.
//!
//! [`AuditLogRepository`] records who changed what and when, capturing
//! old/new values as JSON plus actor metadata (user ID, IP, user agent). The
//! `log_create` / `log_update` / `log_delete` helpers funnel into a single
//! private `log_action`, and the `get_*` queries back the audit REST
//! endpoints.
//!
//! Every statement against `audit_log` is here, including the address
//! retention sweep ([`scrub_addresses`](crate::db::audit::scrub_addresses)), the checkpoint reads, and the
//! `integrity_resign` task's re-MAC.

use axa::postgres_sqlx::Db;
use serde_json::Value as JsonValue;
use sqlx::PgPool;
use uuid::Uuid;

use super::convert::offset_to_ts;
use super::models::{AuditLogRaw, audit_log};
use super::{not_updated, to_i64};

use crate::Result;
use crate::compliance::audit_chain;

/// Postgres advisory-lock key serialising chain appends.
pub const CHAIN_LOCK_KEY: i64 = 0x6D78_695F_776B_7272; // "mxi_wkrr"

/// Take the chain's append lock ([`CHAIN_LOCK_KEY`]) on `conn`, held to
/// the end of the enclosing transaction.
///
/// Every chained append takes it itself; this is for a caller that needs
/// it *earlier* in the same transaction. The GDPR erasure takes it before
/// its redaction sweep (WK-E2), as case's and person's do, so no audit
/// row about the subject can commit between the sweep and the erasure's
/// own `erased` row and survive unredacted. Taking it again in the same
/// transaction is a no-op, since advisory locks are re-entrant per
/// session.
///
/// # Errors
///
/// When the lock query fails.
pub async fn lock_chain(conn: &mut sqlx::PgConnection) -> Result<()> {
    sqlx::query!("SELECT pg_advisory_xact_lock($1)", CHAIN_LOCK_KEY)
        .execute(conn)
        .await?;
    Ok(())
}

/// Actor metadata recorded alongside an audit entry, borrowed for the duration
/// of the write. Groups the user/IP/user-agent triple so the `log_*` helpers
/// take a single argument rather than three.
#[derive(Debug, Clone, Copy, Default)]
pub struct AuditActor<'a> {
    /// Acting user's identifier.
    pub user_id: Option<&'a str>,
    /// Originating client IP address.
    pub ip_address: Option<&'a str>,
    /// Originating client user-agent string.
    pub user_agent: Option<&'a str>,
}

/// Repository that writes and queries entries in the `audit_log` table.
pub struct AuditLogRepository {
    /// The pool used for all audit reads and writes.
    db: PgPool,
}

/// The `entity_type` spellings that mean "worker", newest first in
/// preference order.
///
/// One list, because a per-entity audit query that filters on a single
/// spelling silently drops the rows written under another — and a silently
/// short audit answer is worse than an error, since nothing about the
/// response says it is incomplete.
///
/// - `"Worker"` — the canonical spelling. Repository mutations have always
///   used it, and every writer uses it now.
/// - `"worker"` — two writers used it: the read-auditing path between the
///   audit chain landing and 2026-07-26, and the `audit_workers_changes`
///   database trigger. A query for one spelling returned none of the
///   other's rows, so the per-entity audit endpoint silently omitted
///   every read, and an accounting of disclosures built on it would have
///   looked empty while disclosures were being recorded. The trigger is
///   dropped by `m20260726_000003_drop_audit_triggers`, but its rows
///   remain and are still part of the record.
///
/// Historical rows are **not** rewritten to the canonical spelling.
/// `entity_type` is bound into the audit chain's row digest, so an
/// `UPDATE` normalising it would make every affected chained row fail
/// verification — the chain would correctly report that someone had
/// edited the audit trail, because someone had. Tolerating the spelling on
/// read is the only option that keeps both the history and its integrity.
pub const ENTITY_TYPE_SPELLINGS: [&str; 2] = ["Worker", "worker"];

/// Expand `entity_type` to every spelling that means the same entity.
///
/// Only the canonical entity name expands; anything else (for example
/// `"WorkerBulkExport"`, which the bulk pipeline audits under its own
/// type) is returned unchanged, so this cannot silently widen an unrelated
/// query.
#[must_use]
pub fn entity_type_spellings(entity_type: &str) -> Vec<&str> {
    if entity_type == "Worker" {
        ENTITY_TYPE_SPELLINGS.to_vec()
    } else {
        vec![entity_type]
    }
}

impl AuditLogRepository {
    /// Wraps an existing database connection in an audit repository.
    #[must_use]
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    /// Records a `CREATE` action, storing `new_values` (no prior state).
    ///
    /// The `old_values` column is left null because a created record has no
    /// before-state; `new_values` is the JSON snapshot of the new record.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying audit-row insert fails (e.g. a
    /// database connectivity or constraint error).
    pub async fn log_create(
        &self,
        entity_type: &str,
        entity_id: Uuid,
        new_values: JsonValue,
        actor: &AuditActor<'_>,
    ) -> Result<()> {
        self.log_action(
            "CREATE",
            entity_type,
            entity_id,
            None,
            Some(new_values),
            actor,
        )
        .await
    }

    /// Records an `UPDATE` action, storing both `old_values` and `new_values`
    /// so the entry captures the full before/after diff.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying audit-row insert fails.
    pub async fn log_update(
        &self,
        entity_type: &str,
        entity_id: Uuid,
        old_values: JsonValue,
        new_values: JsonValue,
        actor: &AuditActor<'_>,
    ) -> Result<()> {
        self.log_action(
            "UPDATE",
            entity_type,
            entity_id,
            Some(old_values),
            Some(new_values),
            actor,
        )
        .await
    }

    /// Records a `DELETE` action, storing `old_values` (no new state).
    ///
    /// The `new_values` column is left null because a deleted record has no
    /// after-state; `old_values` preserves the record as it was before
    /// (soft-)deletion.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying audit-row insert fails.
    pub async fn log_delete(
        &self,
        entity_type: &str,
        entity_id: Uuid,
        old_values: JsonValue,
        actor: &AuditActor<'_>,
    ) -> Result<()> {
        self.log_action(
            "DELETE",
            entity_type,
            entity_id,
            Some(old_values),
            None,
            actor,
        )
        .await
    }

    /// [`Self::log_create`] on the caller's connection `conn`, so the row
    /// commits with the write it records.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying audit-row insert fails.
    pub async fn log_create_on(
        &self,
        conn: impl Into<Db<'_>>,
        entity_type: &str,
        entity_id: Uuid,
        new_values: JsonValue,
        actor: &AuditActor<'_>,
    ) -> Result<()> {
        self.log_chained_on(
            conn,
            "CREATE",
            entity_type,
            entity_id,
            None,
            Some(new_values),
            actor,
            None,
            false,
        )
        .await
    }

    /// [`Self::log_update`] on the caller's connection `conn`, so the row
    /// commits with the write it records.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying audit-row insert fails.
    pub async fn log_update_on(
        &self,
        conn: impl Into<Db<'_>>,
        entity_type: &str,
        entity_id: Uuid,
        old_values: JsonValue,
        new_values: JsonValue,
        actor: &AuditActor<'_>,
    ) -> Result<()> {
        self.log_chained_on(
            conn,
            "UPDATE",
            entity_type,
            entity_id,
            Some(old_values),
            Some(new_values),
            actor,
            None,
            false,
        )
        .await
    }

    /// [`Self::log_delete`] on the caller's connection `conn`, so the row
    /// commits with the write it records.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying audit-row insert fails.
    pub async fn log_delete_on(
        &self,
        conn: impl Into<Db<'_>>,
        entity_type: &str,
        entity_id: Uuid,
        old_values: JsonValue,
        actor: &AuditActor<'_>,
    ) -> Result<()> {
        self.log_chained_on(
            conn,
            "DELETE",
            entity_type,
            entity_id,
            Some(old_values),
            None,
            actor,
            None,
            false,
        )
        .await
    }

    /// Records an `EXPORT` action, storing the export `details` (actor,
    /// filter, format, masking profile, row count) as the new-values
    /// snapshot, with no prior snapshot. Used for the bulk export/read
    /// compliance trail (`bulk-import-export.md` §8, cross-service-linking
    /// §8) — a bulk extract of personal data is itself an audited event.
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying audit-row insert fails.
    pub async fn log_export(
        &self,
        entity_type: &str,
        entity_id: Uuid,
        details: JsonValue,
        actor: &AuditActor<'_>,
    ) -> Result<()> {
        self.log_action("EXPORT", entity_type, entity_id, None, Some(details), actor)
            .await
    }

    /// Inserts one audit row. Shared implementation behind the typed
    /// `log_create`/`log_update`/`log_delete` helpers; stamps a fresh UUID and
    /// the current UTC time so callers never supply identity or timing.
    ///
    /// # Errors
    ///
    /// Returns an error if the row insert fails.
    async fn log_action(
        &self,
        action: &str,
        entity_type: &str,
        entity_id: Uuid,
        old_values: Option<JsonValue>,
        new_values: Option<JsonValue>,
        actor: &AuditActor<'_>,
    ) -> Result<()> {
        self.log_chained(
            action,
            entity_type,
            entity_id,
            old_values,
            new_values,
            actor,
            None,
            false,
        )
        .await
    }

    /// Record one **read/disclosure** access (HIPAA §164.312(b),
    /// §164.528), carrying the caller's declared purpose-of-use context
    /// and whether the access was an outward disclosure.
    ///
    /// Separate from the mutation path because the two differ in what
    /// they mean, not just in their arguments: a mutation records a
    /// change, an access records that data was *seen*. Only the latter
    /// can be a disclosure.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the audit row insert fails.
    pub async fn log_access(
        &self,
        entity_type: &str,
        entity_id: Uuid,
        action: &str,
        actor: &AuditActor<'_>,
        access: &crate::compliance::disclosure::AccessContext,
    ) -> Result<()> {
        self.log_access_on(&self.db, entity_type, entity_id, action, actor, access)
            .await
    }

    /// [`Self::log_access`] on the caller's connection or transaction.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the audit row insert fails.
    pub async fn log_access_on(
        &self,
        conn: impl Into<Db<'_>>,
        entity_type: &str,
        entity_id: Uuid,
        action: &str,
        actor: &AuditActor<'_>,
        access: &crate::compliance::disclosure::AccessContext,
    ) -> Result<()> {
        self.log_chained_on(
            conn,
            action,
            entity_type,
            entity_id,
            None,
            None,
            actor,
            Some(access.to_json()),
            access.is_disclosure(),
        )
        .await
    }

    /// Redact every audit row about one entity: destroy the value
    /// snapshots and stamp `redacted_at`, **keeping `hash` and
    /// `prev_hash`**. Returns how many rows were redacted.
    ///
    /// Keeping the digests is the whole design. Deleting the rows would
    /// honour GDPR Art. 17 and destroy HIPAA §164.312(c) integrity;
    /// refusing the erasure would do the reverse. Redaction destroys the
    /// content while leaving each row's stored hash and linkage in place,
    /// so [`audit_chain::verify`] still checks across it and the chain as
    /// a whole keeps verifying. `redacted_at` is what tells a reader that
    /// the missing content was erased on purpose rather than lost.
    ///
    /// Already-redacted rows are skipped, so re-running an erasure does
    /// not restamp them with a later time and misreport when the data
    /// actually went.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the update fails.
    pub async fn redact_for_entity(&self, conn: impl Into<Db<'_>>, entity_id: Uuid) -> Result<u64> {
        let now = audit_chain::trunc_micros(time::OffsetDateTime::now_utc());
        let mut conn = conn.into().acquire().await?;
        let result = sqlx::query!(
            "UPDATE audit_log SET old_values = NULL, new_values = NULL, redacted_at = $2
             WHERE entity_id = $1 AND redacted_at IS NULL",
            entity_id,
            offset_to_ts(now),
        )
        .execute(&mut *conn)
        .await?;
        Ok(result.rows_affected())
    }

    /// Append the chained `erased` accountability row for a GDPR Art. 17
    /// erasure.
    ///
    /// Deliberately carries no value snapshot: it records *that* a record
    /// was erased, by whom, and when — the controller's own accountability
    /// record under the Art. 17(3)(b) legal-obligation carve-out — and
    /// nothing about the data subject. It is therefore never itself
    /// redacted.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the insert fails.
    pub async fn log_erasure(
        &self,
        conn: impl Into<Db<'_>>,
        entity_id: Uuid,
        actor: Option<&str>,
        client: Option<std::net::IpAddr>,
        context: JsonValue,
        disclosure: bool,
    ) -> Result<()> {
        let client = client.map(|address| address.to_string());
        let audit_actor = AuditActor {
            user_id: actor,
            ip_address: client.as_deref(),
            user_agent: None,
        };
        self.log_chained_on(
            conn,
            crate::compliance::erasure::ACTION_ERASED,
            "Worker",
            entity_id,
            None,
            None,
            &audit_actor,
            Some(context),
            disclosure,
        )
        .await
    }

    /// The chained insert both write paths share.
    ///
    /// Every row binds its own content and its predecessor's hash, so the
    /// trail can prove it was not rewritten (HIPAA §164.312(c)); see
    /// [`crate::compliance::audit_chain`].
    #[allow(clippy::too_many_arguments)]
    async fn log_chained(
        &self,
        action: &str,
        entity_type: &str,
        entity_id: Uuid,
        old_values: Option<JsonValue>,
        new_values: Option<JsonValue>,
        actor: &AuditActor<'_>,
        context: Option<JsonValue>,
        disclosure: bool,
    ) -> Result<()> {
        self.log_chained_on(
            &self.db,
            action,
            entity_type,
            entity_id,
            old_values,
            new_values,
            actor,
            context,
            disclosure,
        )
        .await
    }

    /// The connection-generic chained insert.
    ///
    /// Split out from [`Self::log_chained`] so an audit row can be written
    /// **inside a caller's transaction** — GDPR Art. 17 erasure needs the
    /// redaction sweep and its `erased` accountability row to commit
    /// together with the data destruction, and a row written on
    /// `self.db` would land outside that transaction and survive a
    /// rollback that undid the erasure it claims to record.
    #[allow(clippy::too_many_arguments)]
    async fn log_chained_on(
        &self,
        conn: impl Into<Db<'_>>,
        action: &str,
        entity_type: &str,
        entity_id: Uuid,
        old_values: Option<JsonValue>,
        new_values: Option<JsonValue>,
        actor: &AuditActor<'_>,
        context: Option<JsonValue>,
        disclosure: bool,
    ) -> Result<()> {
        // Serialise the read-head/append pair so two concurrent writers
        // cannot claim the same predecessor and fork the chain. The lock,
        // the head read and the insert all run on one connection, so under
        // a transaction the lock covers both.
        let mut conn = conn.into().acquire().await?;
        sqlx::query!("SELECT pg_advisory_xact_lock($1)", CHAIN_LOCK_KEY)
            .execute(&mut *conn)
            .await?;
        // Both chain heads from the same row, so each algorithm binds
        // its *own* predecessor. Binding the SHA-256 head into the SHA-3
        // digest would make the second chain's linkage rest on SHA-256's
        // collision resistance — the dependency two algorithms exist to
        // avoid.
        let (prev_hash, prev_hash_sha3) = Self::chain_heads(&mut *conn).await?;

        let id = Uuid::new_v4();
        // Truncated to microseconds so the value hashed here is the value
        // Postgres returns (see `compliance::audit_chain`).
        let timestamp = audit_chain::trunc_micros(time::OffsetDateTime::now_utc());
        let committed = actor.ip_address.map(audit_chain::commit_address);
        let (ip_salt, ip_commitment) = committed.unzip();
        let mut chain_input = audit_chain::ChainInput {
            prev_hash: prev_hash.as_deref(),
            id,
            timestamp_micros: audit_chain::micros(timestamp),
            user_id: actor.user_id,
            action,
            entity_type,
            entity_id,
            old_values: old_values.as_ref(),
            new_values: new_values.as_ref(),
            ip_address: actor.ip_address,
            ip_commitment: ip_commitment.as_deref(),
            user_agent: actor.user_agent,
            context: context.as_ref(),
            disclosure,
        };
        let hash = audit_chain::row_hash(&chain_input);
        chain_input.prev_hash = prev_hash_sha3.as_deref();
        let hash_sha3 = audit_chain::row_hash_sha3(&chain_input);
        // Keyed over the SHA-256 pre-image, so the MAC binds the same
        // chain position the primary digest does.
        chain_input.prev_hash = prev_hash.as_deref();
        let mac = crate::compliance::mac::tag(
            crate::compliance::mac::Domain::AuditChain,
            &audit_chain::preimage(&chain_input),
        );

        // `seq` is a BIGSERIAL: Postgres assigns the append order.
        sqlx::query!(
            "INSERT INTO audit_log
                 (id, timestamp, user_id, action, entity_type, entity_id, old_values,
                  new_values, ip_address, user_agent, prev_hash, prev_hash_sha3, hash_sha3,
                  mac, hash, context, disclosure, redacted_at, ip_salt, ip_commitment)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
                     $17, NULL, $18, $19)",
            id,
            offset_to_ts(timestamp),
            actor.user_id,
            action,
            entity_type,
            entity_id,
            old_values,
            new_values,
            actor.ip_address,
            actor.user_agent,
            prev_hash,
            prev_hash_sha3,
            hash_sha3,
            mac,
            hash,
            context,
            disclosure,
            ip_salt,
            ip_commitment,
        )
        .execute(&mut *conn)
        .await?;

        Ok(())
    }

    /// Both chain heads — `(SHA-256, SHA-3)` — from the same row.
    ///
    /// Read together so an append binds each algorithm's own predecessor.
    ///
    /// # Errors
    ///
    /// Returns an error if the query fails.
    pub async fn chain_heads(conn: impl Into<Db<'_>>) -> Result<(Option<String>, Option<String>)> {
        let mut conn = conn.into().acquire().await?;
        let last = sqlx::query!("SELECT hash, hash_sha3 FROM audit_log ORDER BY seq DESC LIMIT 1")
            .fetch_optional(&mut *conn)
            .await?;
        Ok(match last {
            Some(row) => (row.hash, row.hash_sha3),
            None => (None, None),
        })
    }

    /// The current SHA-256 chain head: the most recent row's `hash`, or
    /// `None` when the trail is empty (or its last row predates the
    /// chain).
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the query fails.
    pub async fn chain_head(&self) -> Result<Option<String>> {
        Ok(Self::chain_heads(&self.db).await?.0)
    }

    /// The newest `limit` rows in **ascending `seq` order** — the shape
    /// [`audit_chain::verify`] expects.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the query fails.
    pub async fn chain_tail(&self, limit: u64) -> Result<Vec<audit_log::Model>> {
        let mut rows: Vec<audit_log::Model> = sqlx::query_as!(
            AuditLogRaw,
            "SELECT id, timestamp, user_id, action, entity_type, entity_id, old_values,
                    new_values, ip_address, user_agent, seq, prev_hash, prev_hash_sha3, hash,
                    hash_sha3, mac, context, disclosure, redacted_at, ip_salt, ip_commitment
             FROM audit_log
             ORDER BY seq DESC
             LIMIT $1",
            to_i64(limit),
        )
        .fetch_all(&self.db)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
        rows.reverse();
        Ok(rows)
    }

    /// Verify the newest `limit` rows of the chain.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the query fails.
    pub async fn verify_chain(&self, limit: u64) -> Result<audit_chain::ChainReport> {
        Ok(audit_chain::verify(&self.chain_tail(limit).await?))
    }

    /// Returns up to `limit` audit entries for one entity, newest first.
    ///
    /// Filters by both `entity_type` and `entity_id` so audit IDs are only
    /// unique within an entity type. Backs the per-record audit endpoint.
    ///
    /// # Errors
    ///
    /// Returns an error if the query fails.
    pub async fn get_logs_for_entity(
        &self,
        entity_type: &str,
        entity_id: Uuid,
        limit: u64,
    ) -> Result<Vec<audit_log::Model>> {
        let spellings = entity_type_spellings(entity_type);
        let logs = sqlx::query_as!(
            AuditLogRaw,
            "SELECT id, timestamp, user_id, action, entity_type, entity_id, old_values,
                    new_values, ip_address, user_agent, seq, prev_hash, prev_hash_sha3, hash,
                    hash_sha3, mac, context, disclosure, redacted_at, ip_salt, ip_commitment
             FROM audit_log
             WHERE entity_type = ANY($1::text[]) AND entity_id = $2
             ORDER BY timestamp DESC
             LIMIT $3",
            &spellings as &[&str],
            entity_id,
            to_i64(limit),
        )
        .fetch_all(&self.db)
        .await?;

        Ok(logs.into_iter().map(Into::into).collect())
    }

    /// Every audit row for one entity flagged as an outward
    /// **disclosure**, newest first — the HIPAA §164.528 accounting.
    ///
    /// Accepts every spelling in [`ENTITY_TYPE_SPELLINGS`], so the
    /// accounting cannot silently omit rows written under an older one.
    ///
    /// # Errors
    ///
    /// Returns an error if the query fails.
    pub async fn disclosures_for_entity(
        &self,
        entity_id: Uuid,
        limit: u64,
    ) -> Result<Vec<audit_log::Model>> {
        let logs = sqlx::query_as!(
            AuditLogRaw,
            "SELECT id, timestamp, user_id, action, entity_type, entity_id, old_values,
                    new_values, ip_address, user_agent, seq, prev_hash, prev_hash_sha3, hash,
                    hash_sha3, mac, context, disclosure, redacted_at, ip_salt, ip_commitment
             FROM audit_log
             WHERE entity_type = ANY($1::text[]) AND entity_id = $2 AND disclosure = true
             ORDER BY timestamp DESC
             LIMIT $3",
            &ENTITY_TYPE_SPELLINGS as &[&str],
            entity_id,
            to_i64(limit),
        )
        .fetch_all(&self.db)
        .await?;

        Ok(logs.into_iter().map(Into::into).collect())
    }

    /// Returns the `limit` most recent audit entries across all entities,
    /// newest first. Backs the system-wide recent-activity endpoint.
    ///
    /// # Errors
    ///
    /// Returns an error if the query fails.
    pub async fn get_recent_logs(&self, limit: u64) -> Result<Vec<audit_log::Model>> {
        let logs = sqlx::query_as!(
            AuditLogRaw,
            "SELECT id, timestamp, user_id, action, entity_type, entity_id, old_values,
                    new_values, ip_address, user_agent, seq, prev_hash, prev_hash_sha3, hash,
                    hash_sha3, mac, context, disclosure, redacted_at, ip_salt, ip_commitment
             FROM audit_log
             ORDER BY timestamp DESC
             LIMIT $1",
            to_i64(limit),
        )
        .fetch_all(&self.db)
        .await?;

        Ok(logs.into_iter().map(Into::into).collect())
    }

    /// Returns up to `limit` audit entries performed by `user_id`, newest
    /// first. Backs the per-user audit endpoint.
    ///
    /// # Errors
    ///
    /// Returns an error if the query fails.
    pub async fn get_logs_by_user(
        &self,
        user_id: &str,
        limit: u64,
    ) -> Result<Vec<audit_log::Model>> {
        let logs = sqlx::query_as!(
            AuditLogRaw,
            "SELECT id, timestamp, user_id, action, entity_type, entity_id, old_values,
                    new_values, ip_address, user_agent, seq, prev_hash, prev_hash_sha3, hash,
                    hash_sha3, mac, context, disclosure, redacted_at, ip_salt, ip_commitment
             FROM audit_log
             WHERE user_id = $1
             ORDER BY timestamp DESC
             LIMIT $2",
            user_id,
            to_i64(limit),
        )
        .fetch_all(&self.db)
        .await?;

        Ok(logs.into_iter().map(Into::into).collect())
    }

    /// Every audit row about `entity_id`, in append (`seq`) order,
    /// optionally narrowed to one `entity_type` and one `action`. A
    /// ground-truth read for tests and operators.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the query fails.
    pub async fn rows_for(
        &self,
        entity_type: Option<&str>,
        entity_id: Uuid,
        action: Option<&str>,
    ) -> Result<Vec<audit_log::Model>> {
        let logs = sqlx::query_as!(
            AuditLogRaw,
            "SELECT id, timestamp, user_id, action, entity_type, entity_id, old_values,
                    new_values, ip_address, user_agent, seq, prev_hash, prev_hash_sha3, hash,
                    hash_sha3, mac, context, disclosure, redacted_at, ip_salt, ip_commitment
             FROM audit_log
             WHERE entity_id = $1
               AND ($2::text IS NULL OR entity_type = $2)
               AND ($3::text IS NULL OR action = $3)
             ORDER BY seq",
            entity_id,
            entity_type,
            action,
        )
        .fetch_all(&self.db)
        .await?;
        Ok(logs.into_iter().map(Into::into).collect())
    }

    /// Up to `limit` rows carrying a MAC, oldest first — the
    /// `integrity_resign` task's walk.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the query fails.
    pub async fn rows_with_mac(&self, limit: u64) -> Result<Vec<audit_log::Model>> {
        let logs = sqlx::query_as!(
            AuditLogRaw,
            "SELECT id, timestamp, user_id, action, entity_type, entity_id, old_values,
                    new_values, ip_address, user_agent, seq, prev_hash, prev_hash_sha3, hash,
                    hash_sha3, mac, context, disclosure, redacted_at, ip_salt, ip_commitment
             FROM audit_log
             WHERE mac IS NOT NULL
             ORDER BY seq ASC
             LIMIT $1",
            to_i64(limit),
        )
        .fetch_all(&self.db)
        .await?;
        Ok(logs.into_iter().map(Into::into).collect())
    }

    /// Replace one row's MAC, the only column `integrity_resign` writes.
    /// No matching row is an error.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the update fails or matches
    /// no row.
    pub async fn set_mac(&self, id: Uuid, mac: Option<String>) -> Result<()> {
        let done = sqlx::query!("UPDATE audit_log SET mac = $2 WHERE id = $1", id, mac)
            .execute(&self.db)
            .await?;
        if done.rows_affected() == 0 {
            return Err(not_updated());
        }
        Ok(())
    }
}

/// The newest chained row, as `(seq, hash)`: the anchor a checkpoint
/// records. `None` when no row carries a hash.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn latest_chained_row(db: &PgPool) -> Result<Option<(i64, Option<String>)>> {
    let row = sqlx::query!(
        "SELECT seq, hash FROM audit_log WHERE hash IS NOT NULL ORDER BY seq DESC LIMIT 1"
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| (r.seq, r.hash)))
}

/// The hash of the row at `seq`: `None` when there is no such row, and
/// `Some(None)` when it carries no hash.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn hash_at(db: &PgPool, seq: i64) -> Result<Option<Option<String>>> {
    let row = sqlx::query!("SELECT hash FROM audit_log WHERE seq = $1 LIMIT 1", seq)
        .fetch_optional(db)
        .await?;
    Ok(row.map(|r| r.hash))
}

/// How many rows sit at or before `seq`.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn count_at_or_before(db: &PgPool, seq: i64) -> Result<u64> {
    let n = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM audit_log WHERE seq <= $1"#,
        seq
    )
    .fetch_one(db)
    .await?;
    Ok(u64::try_from(n).unwrap_or(0))
}

/// Audit rows strictly after `after_seq`, ordered monotonically by ascending `seq`.
///
/// Used by [`crate::compliance::siem_export`] to ship unexported audit entries
/// in sequence order without skipping rows.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn rows_after_seq(
    db: &PgPool,
    after_seq: i64,
    limit: u64,
) -> Result<Vec<audit_log::Model>> {
    let logs = sqlx::query_as!(
        AuditLogRaw,
        "SELECT id, timestamp, user_id, action, entity_type, entity_id, old_values,
                new_values, ip_address, user_agent, seq, prev_hash, prev_hash_sha3, hash,
                hash_sha3, mac, context, disclosure, redacted_at, ip_salt, ip_commitment
         FROM audit_log
         WHERE seq > $1
         ORDER BY seq ASC
         LIMIT $2",
        after_seq,
        to_i64(limit),
    )
    .fetch_all(db)
    .await?;
    Ok(logs.into_iter().map(Into::into).collect())
}

/// Read the persistent SIEM export cursor (`siem_export_cursor.last_exported_seq`),
/// defaulting to `0` if the singleton row was cleared.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn siem_cursor_get(db: &PgPool) -> Result<i64> {
    let seq = sqlx::query_scalar!("SELECT last_exported_seq FROM siem_export_cursor WHERE id = 1")
        .fetch_optional(db)
        .await?
        .unwrap_or(0);
    Ok(seq)
}

/// Monotonically advance the persistent SIEM export cursor to at least `seq`.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the upsert fails.
pub async fn siem_cursor_advance(db: &PgPool, seq: i64) -> Result<()> {
    sqlx::query!(
        "INSERT INTO siem_export_cursor (id, last_exported_seq, updated_at)
         VALUES (1, $1, NOW())
         ON CONFLICT (id) DO UPDATE
         SET last_exported_seq = GREATEST(siem_export_cursor.last_exported_seq, EXCLUDED.last_exported_seq),
             updated_at = NOW()",
        seq,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Record that the collector rejected `rejected` of the `batch` records
/// between `first` and `last`, and advance the cursor past them, together.
///
/// # Errors
///
/// When either write fails.
pub async fn siem_record_rejection(
    db: &PgPool,
    first: i64,
    last: i64,
    batch: i64,
    rejected: i64,
) -> Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query!(
        "INSERT INTO siem_export_rejections
             (first_seq, last_seq, batch_records, rejected_records)
         VALUES ($1, $2, $3, $4)",
        first,
        last,
        batch,
        rejected,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO siem_export_cursor (id, last_exported_seq, updated_at)
         VALUES (1, $1, NOW())
         ON CONFLICT (id) DO UPDATE
         SET last_exported_seq = GREATEST(siem_export_cursor.last_exported_seq, EXCLUDED.last_exported_seq),
             updated_at = NOW()",
        last,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The instant before which a row is older than `days`, by this process's
/// clock. `"timestamp"` is stamped by this process, not the database,
/// because the chain hashes it, so the edge is measured on the same clock:
/// Postgres `now()` would move it by however far the two clocks differ.
fn retention_cutoff(days: i32) -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now() - chrono::Duration::days(i64::from(days))
}

/// Remove the caller's address and its salt from rows older than `days`,
/// where the chain does not bind the address itself, returning how many
/// went ([`crate::compliance::address_retention`]). One statement, so
/// replicas running it together do no harm.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the update fails.
pub async fn scrub_addresses(db: &PgPool, days: i32) -> Result<u64> {
    let done = sqlx::query!(
        r#"UPDATE audit_log SET ip_address = NULL, ip_salt = NULL
           WHERE ip_address IS NOT NULL
             AND "timestamp" < $1
             AND (ip_commitment IS NOT NULL OR hash IS NULL OR redacted_at IS NOT NULL)"#,
        retention_cutoff(days),
    )
    .execute(db)
    .await?;
    Ok(done.rows_affected())
}

/// Count unredacted `audit_log` rows whose `"timestamp"` predates `cutoff` (`NW-13`).
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn count_expired_audit_rows(
    db: &PgPool,
    cutoff: chrono::DateTime<chrono::Utc>,
) -> Result<u64> {
    let n = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM audit_log WHERE "timestamp" < $1 AND redacted_at IS NULL"#,
        cutoff,
    )
    .fetch_one(db)
    .await?;
    Ok(u64::try_from(n).unwrap_or(0))
}

/// Redact PII/content columns on expired `audit_log` rows (`"timestamp" < cutoff` and
/// `redacted_at IS NULL`), stamping `redacted_at` while leaving `prev_hash`,
/// `prev_hash_sha3`, `hash`, `hash_sha3`, `mac`, `ip_commitment`, and `seq` intact
/// so [`crate::compliance::audit_chain::verify`] continues verifying linkage (`NW-13`).
///
/// Caller must hold [`lock_chain`] on `conn` inside an enclosing transaction.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the update fails.
pub async fn redact_expired_audit_rows(
    conn: &mut sqlx::PgConnection,
    cutoff: chrono::DateTime<chrono::Utc>,
) -> Result<u64> {
    let now = audit_chain::trunc_micros(time::OffsetDateTime::now_utc());
    let done = sqlx::query!(
        r#"UPDATE audit_log
           SET old_values = NULL,
               new_values = NULL,
               user_id = NULL,
               ip_address = NULL,
               ip_salt = NULL,
               user_agent = NULL,
               context = NULL,
               redacted_at = $2
           WHERE "timestamp" < $1 AND redacted_at IS NULL"#,
        cutoff,
        offset_to_ts(now),
    )
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected())
}

/// How many rows past `days` still hold an address their chain hash
/// binds, so cannot be scrubbed.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if the query fails.
pub async fn count_unscrubbable_addresses(db: &PgPool, days: i32) -> Result<i64> {
    let n = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM audit_log
           WHERE ip_address IS NOT NULL
             AND "timestamp" < $1
             AND ip_commitment IS NULL AND hash IS NOT NULL AND redacted_at IS NULL"#,
        retention_cutoff(days),
    )
    .fetch_one(db)
    .await?;
    Ok(n)
}

/// Database-backed pins for the tamper-evident audit chain
/// ([`crate::compliance::audit_chain`]).
///
/// These need a migrated `PostgreSQL` via `DB_URL` and are
/// `#[ignore]`d, matching this crate's other DB tests. They exist because
/// the chain's riskiest property cannot be checked without a database: a
/// digest computed in Rust before an `INSERT` must still match after
/// Postgres has stored the snapshots as `jsonb` (which reorders object
/// keys) and returned `timestamp` as a `timestamptz`.
///
/// They touch only `audit_log`, deliberately — it has no foreign keys to
/// the worker tables, so these pins stay green independently of the rest
/// of the schema.
#[cfg(test)]
mod chain_tests {
    /// The canonical name expands to every historical spelling, so a
    /// per-entity audit query cannot silently drop rows written under an
    /// older one.
    #[test]
    fn canonical_entity_type_expands_to_every_spelling() {
        let spellings = super::entity_type_spellings("Worker");
        assert!(spellings.contains(&"Worker"), "the canonical spelling");
        assert_eq!(
            spellings.len(),
            super::ENTITY_TYPE_SPELLINGS.len(),
            "the expansion must be the full list, not a subset"
        );
        // Used by both the old read-auditing path and the trigger.
        assert!(spellings.contains(&"worker"));
    }

    /// Anything that is not the canonical entity name is returned
    /// unchanged, so this cannot widen an unrelated query — the bulk
    /// pipeline audits under its own `WorkerBulkExport` type.
    #[test]
    fn other_entity_types_are_not_widened() {
        assert_eq!(
            super::entity_type_spellings("WorkerBulkExport"),
            vec!["WorkerBulkExport"]
        );
        assert_eq!(
            super::entity_type_spellings("organization"),
            vec!["organization"]
        );
        // Case matters: the lower-case spelling is a *legacy value*, not a
        // second canonical name, so asking for it must not expand.
        assert_eq!(super::entity_type_spellings("worker"), vec!["worker"]);
    }

    use super::AuditLogRepository;
    use crate::compliance::audit_chain;
    use crate::db::audit::AuditActor;
    use serial_test::serial;
    use sqlx::PgPool;
    use uuid::Uuid;

    async fn connect() -> PgPool {
        let url = std::env::var("DB_URL").expect("DB_URL must be set for DB tests");
        PgPool::connect(&url).await.expect("connect to DB_URL")
    }

    /// Remove every audit row, so a run starts from an empty chain.
    async fn clear(db: &PgPool) {
        sqlx::query!("DELETE FROM audit_log")
            .execute(db)
            .await
            .expect("clear audit_log");
    }

    fn ctx() -> AuditActor<'static> {
        AuditActor {
            user_id: Some("alice"),
            ip_address: Some("203.0.113.7"),
            user_agent: Some("curl/8"),
        }
    }

    /// **The load-bearing pin.** Rows written through the repository
    /// verify after a full Postgres round-trip — `jsonb` key reordering
    /// and `timestamptz` conversion included.
    #[tokio::test]
    #[serial]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn chain_survives_a_jsonb_round_trip() {
        let db = connect().await;
        clear(&db).await;
        let repo = AuditLogRepository::new(db.clone());
        let entity = Uuid::new_v4();

        // Deliberately key-disordered payloads: Postgres will reorder them.
        repo.log_create(
            "worker",
            entity,
            serde_json::json!({ "z_last": 1, "a_first": 2, "nested": { "y": 1, "x": 2 } }),
            &ctx(),
        )
        .await
        .expect("log create");
        repo.log_update(
            "worker",
            entity,
            serde_json::json!({ "a_first": 2 }),
            serde_json::json!({ "a_first": 3, "z_last": 1 }),
            &ctx(),
        )
        .await
        .expect("log update");
        repo.log_delete(
            "worker",
            entity,
            serde_json::json!({ "a_first": 3 }),
            &ctx(),
        )
        .await
        .expect("log delete");

        let report = repo.verify_chain(1000).await.expect("verify");
        assert!(report.verified, "chain must verify: {:?}", report.breaks);
        assert_eq!(report.rows, 3);
        assert_eq!(report.intact, 3);
        assert_eq!(report.unchained, 0, "every write must be chained");
        assert!(report.head.is_some());
    }

    /// Rewriting a row with raw SQL is reported as a `content` break — the
    /// property the chain exists to provide.
    #[tokio::test]
    #[serial]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn tampering_with_a_row_breaks_verification() {
        let db = connect().await;
        clear(&db).await;
        let repo = AuditLogRepository::new(db.clone());
        let entity = Uuid::new_v4();
        repo.log_create(
            "worker",
            entity,
            serde_json::json!({ "family_name": "Smith" }),
            &ctx(),
        )
        .await
        .expect("log create");
        assert!(repo.verify_chain(1000).await.expect("verify").verified);

        sqlx::query!(
            r#"UPDATE audit_log
               SET new_values = jsonb_set(new_values, '{family_name}', '"Tampered"')
               WHERE new_values IS NOT NULL"#
        )
        .execute(&db)
        .await
        .expect("tamper");

        let report = repo.verify_chain(1000).await.expect("verify");
        assert!(!report.verified, "an edited row must break verification");
        assert!(report.breaks.iter().any(|b| b.kind == "content"));
        // Leave no deliberately-corrupted trail behind. These two tests
        // are the only ones that damage the chain on purpose, and the
        // database is shared with every other DB-gated target in the
        // crate — a tampered row left here surfaced later as a `content`
        // break in the integration suite's `/api/audit/verify` test,
        // which looked like a product defect and was not.
        clear(&db).await;
    }

    /// The sweep empties an old row's address and leaves the row verifying
    /// with its content still checked, which `redacted_at` would not.
    #[tokio::test]
    #[serial]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn an_old_address_goes_and_the_chain_still_verifies() {
        use crate::compliance::address_retention::{scrub, unscrubbable};

        let db = connect().await;
        clear(&db).await;
        let repo = AuditLogRepository::new(db.clone());
        for _ in 0..2 {
            repo.log_create("person", Uuid::new_v4(), serde_json::json!({}), &ctx())
                .await
                .expect("log create");
        }

        assert_eq!(scrub(&db, 7).await.expect("scrub"), 0, "nothing is old yet");
        // A retention of minus one day puts the cutoff a day ahead, so it
        // takes every row. Zero would compare the app's clock, which stamps
        // the rows, with the database's, which sets the cutoff, and fail
        // whenever the database runs a few milliseconds behind.
        assert_eq!(scrub(&db, -1).await.expect("scrub"), 2);
        assert_eq!(
            scrub(&db, -1).await.expect("scrub"),
            0,
            "nothing left to do"
        );

        let rows = repo.chain_tail(10).await.expect("rows");
        assert!(
            rows.iter()
                .all(|row| row.ip_address.is_none() && row.ip_salt.is_none())
        );
        assert!(rows.iter().all(|row| row.ip_commitment.is_some()));
        let report = repo.verify_chain(1000).await.expect("verify");
        assert!(report.verified, "{:?}", report.breaks);
        assert_eq!(report.intact, 2, "content was checked, not skipped");
        assert_eq!(report.redacted, 0);
        assert_eq!(unscrubbable(&db, -1).await.expect("count"), 0);
        clear(&db).await;
    }

    /// Deleting a row breaks its successor's linkage — the property an
    /// append-only convention alone cannot provide, and the reason the
    /// chain binds a predecessor at all.
    #[tokio::test]
    #[serial]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn deleting_a_row_breaks_linkage() {
        let db = connect().await;
        clear(&db).await;
        let repo = AuditLogRepository::new(db.clone());
        let entity = Uuid::new_v4();
        for i in 0..3 {
            repo.log_create("worker", entity, serde_json::json!({ "n": i }), &ctx())
                .await
                .expect("log create");
        }
        assert!(repo.verify_chain(1000).await.expect("verify").verified);

        sqlx::query!("DELETE FROM audit_log WHERE seq = (SELECT MIN(seq) + 1 FROM audit_log)")
            .execute(&db)
            .await
            .expect("delete a row");

        let report = repo.verify_chain(1000).await.expect("verify");
        assert!(!report.verified, "a deleted row must break the chain");
        assert!(report.breaks.iter().any(|b| b.kind == "linkage"));
        // Leave no deliberately-corrupted trail behind. These two tests
        // are the only ones that damage the chain on purpose, and the
        // database is shared with every other DB-gated target in the
        // crate — a tampered row left here surfaced later as a `content`
        // break in the integration suite's `/api/audit/verify` test,
        // which looked like a product defect and was not.
        clear(&db).await;
    }

    /// A read/disclosure access is chained like any other row, and
    /// carries the caller's declared purpose and recipient in `context`
    /// with `disclosure` set — the §164.528 distinction, persisted.
    #[tokio::test]
    #[serial]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn read_access_is_chained_and_flagged_as_a_disclosure() {
        use crate::compliance::disclosure::AccessContext;

        let db = connect().await;
        clear(&db).await;
        let repo = AuditLogRepository::new(db.clone());
        let entity = Uuid::new_v4();

        // A research read released to a named recipient: a disclosure.
        let outward = AccessContext::from_parts(Some("research"), Some("University"), None);
        repo.log_access("worker", entity, "read", &ctx(), &outward)
            .await
            .expect("log access");
        // A care read with no recipient: an internal access.
        let internal = AccessContext::from_parts(Some("care"), None, None);
        repo.log_access("worker", entity, "read", &ctx(), &internal)
            .await
            .expect("log access");

        let rows = repo.chain_tail(10).await.expect("tail");
        assert_eq!(rows.len(), 2);
        assert!(rows[0].disclosure, "a named recipient is a disclosure");
        assert!(!rows[1].disclosure, "a care read is an internal access");
        assert_eq!(
            rows[0]
                .context
                .as_ref()
                .and_then(|c| c["purpose_of_use"].as_str()),
            Some("research"),
            "the declared purpose is persisted"
        );

        // Chaining the access rows must not weaken the chain.
        let report = repo.verify_chain(1000).await.expect("verify");
        assert!(report.verified, "{:?}", report.breaks);
        assert_eq!(report.intact, 2);
    }

    /// The stored timestamp round-trips at exactly microsecond precision,
    /// which is what makes the digest reproducible.
    #[tokio::test]
    #[serial]
    #[ignore = "requires a running PostgreSQL via DB_URL"]
    async fn stored_timestamp_is_microsecond_exact() {
        let db = connect().await;
        clear(&db).await;
        let repo = AuditLogRepository::new(db.clone());
        repo.log_create("worker", Uuid::new_v4(), serde_json::json!({}), &ctx())
            .await
            .expect("log create");
        let rows = repo.chain_tail(1).await.expect("tail");
        let stored = rows.first().expect("one row").timestamp;
        assert_eq!(
            audit_chain::trunc_micros(stored),
            stored,
            "Postgres returned sub-microsecond precision the writer did not truncate"
        );
    }
}
