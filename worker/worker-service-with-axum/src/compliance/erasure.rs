//! GDPR Art. 17 erasure that survives an immutable, tamper-evident trail.
//!
//! Ported from the care-pathway reference implementation
//! (`agents/share/compliance-for-healthcare.md` §2.2). The right to
//! erasure and an append-only audit chain pull in opposite directions:
//! honouring one by deleting rows destroys the other. Neither "delete the
//! audit trail" nor "refuse the erasure" is acceptable, so the family
//! resolves it with **redaction**:
//!
//! 1. The worker's personal data is destroyed and the record is
//!    soft-deleted — the data is gone, the identifier is not, so
//!    references from other services resolve to "erased" rather than
//!    dangling.
//! 2. Every audit row about the worker has its value snapshots destroyed
//!    and `redacted_at` stamped, while its `hash` and `prev_hash` are left
//!    intact — so `super::audit_chain::verify` still checks linkage
//!    across it and the chain as a whole keeps verifying.
//! 3. A final `erased` audit row is appended, chained normally, recording
//!    who erased what and when.
//!
//! Copies of the record go in the same transaction: its `event_outbox` rows
//! (published ones deleted, unpublished ones shipped without the name), the
//! review queue's evidence about it, the roles on its cross-service links, and
//! the audit rows of those links and of its assessments. A record it was merged with holds a copy too, but
//! is a record in its own right, so it is reported, not erased (UPD-4).
//!
//! The erasure is announced like any other change: an `unlinked` event for
//! each cross-service edge it withdrew, and a `deleted` one if the record was
//! live, both under the tombstone name. Otherwise the link graph would keep
//! the edges.
//!
//! What survives is the **fact** that a record existed and was erased, by
//! whom, and when — the controller's own accountability record under the
//! Art. 17(3)(b) legal-obligation carve-out — and nothing about the data
//! subject.
//!
//! Erasure is **irreversible**: nothing retained can reconstruct the
//! payload, and no snapshot of it remains.
//!
//! ## Why this differs from the care-pathway reference
//!
//! care-pathway and case store their whole payload as one JSONB column,
//! so erasure there is a single `UPDATE` replacing it with a tombstone.
//! A worker is **relational**: names, identifiers, addresses, contacts,
//! documents, emergency contacts (and their telecom rows), photos, links,
//! match scores, and **assessments** each live in their own table, and
//! the `workers` row itself carries `gender`, `birth_date`, `tax_id`,
//! `worker_type`, `deceased_datetime`, and `marital_status`. Tombstoning
//! one column would leave the actual personal data untouched in eleven
//! others.
//!
//! `worker_assessments` is the table this service has and person does
//! not, and it is the most sensitive one here: aptitude, personality, and
//! psychometric results, with scores and score bands. An erasure that
//! swept names and addresses but left a psychometric profile keyed to the
//! worker id would miss the data a subject is most likely to be asking
//! about.
//!
//! So erasure here **deletes** the child rows outright and **scrubs** the
//! parent row's own personal fields. Deletion rather than tombstoning is
//! right for the children because, unlike the audit rows, nothing hashes
//! or links them — there is no integrity property that their absence
//! would break, and a retained-but-blanked row would still leak how many
//! addresses or identifiers a subject had.
//!
//! One name row is written back as a tombstone, flagged as the primary
//! name. The service's read paths assume a worker has a primary name; a
//! worker with none fails to assemble ("Worker has no primary name"), so
//! an erased record would become a landmine rather than degrading
//! cleanly (WK-E3: the tombstone used to be inserted non-primary).

use entity_ref::EntityRef;
use serde::Serialize;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::api::rest::links::link_envelope;
use crate::compliance::disclosure::AccessContext;
use crate::db::models::entity_links;
use crate::db::outbox::OutboxInsert;
use crate::streaming::producer::erased_worker;
use crate::streaming::{Envelope, EventKind, EventProducer, WorkerEvent, transport};

/// The audit action verb an erasure appends.
pub const ACTION_ERASED: &str = "erased";

/// The family name an erased worker carries. Not blank, so the row still
/// satisfies the service's own validation invariants, and unmistakable, so
/// an operator seeing it in a list cannot read it as real data.
pub const TOMBSTONE_NAME: &str = "(erased)";

/// The gender an erased worker carries.
///
/// `unknown` rather than the stored value: gender is personal data, and
/// the column is `NOT NULL`, so it must hold *something*. The schema's
/// own check constraint admits `unknown`, which is also the honest value —
/// after erasure the service genuinely does not know.
pub const TOMBSTONE_GENDER: &str = "unknown";

/// Child tables holding a worker's personal data, each keyed by
/// `worker_id`. Every row is deleted on erasure, except the merge links in
/// `worker_links`, which hold record ids only and lead a later erasure to
/// the other records of the merge.
///
/// Listed explicitly rather than discovered from the schema so that adding
/// a table without considering erasure is a compile-time-visible omission
/// in one place, not a silent leak. `worker_match_scores` is included: a
/// score row names two worker ids and asserts they may be the same human,
/// which is itself an inference about the subject.
const CHILD_TABLES: [&str; 9] = [
    "worker_names",
    "worker_identifiers",
    "worker_addresses",
    "worker_contacts",
    "worker_documents",
    "worker_photos",
    "worker_links",
    "worker_match_scores",
    "worker_assessments",
];

/// What an erasure did — returned to the caller and worth recording,
/// because "erased 0 audit rows" is a meaningfully different outcome from
/// "erased 40".
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // independent facts of one response, not a state
pub struct ErasureOutcome {
    /// The erased worker's public id, which deliberately survives.
    pub id: String,
    /// Whether the record was still active when erasure ran (a
    /// soft-deleted record can still be erased — soft delete is not
    /// erasure, which is exactly why this endpoint exists).
    pub was_active: bool,
    /// How many child rows (names, identifiers, addresses, …) were
    /// destroyed.
    pub child_rows_deleted: u64,
    /// How many audit rows had their content redacted.
    pub audit_rows_redacted: u64,
    /// How many cross-service links were withdrawn.
    pub links_withdrawn: u64,
    /// How many `event_outbox` rows were deleted (published) or had the
    /// worker's name blanked (still to ship).
    pub outbox_rows_cleared: u64,
    /// Every other record connected to this one by merges, at any distance
    /// and in both directions, that is not itself erased. Each may hold data
    /// copied from this one, and erasure does not cascade to them: **the
    /// erasure is complete only when the caller has erased each of these
    /// too.** Empty when there are none.
    pub also_held_by: Vec<String>,
    /// Whether a `workers` row was found and scrubbed.
    pub payload_erased: bool,
    /// Restated in the response so a caller cannot mistake this for a
    /// reversible soft delete.
    pub irreversible: bool,
    /// Whether the record was live (not deleted) when erasure ran, so that
    /// the erasure deleted it. Not in the response.
    #[serde(skip)]
    pub was_live: bool,
    /// The far record of each cross-service edge withdrawn. Not in the
    /// response.
    #[serde(skip)]
    pub unlinked: Vec<Uuid>,
}

impl ErasureOutcome {
    /// Tell `events` what this erasure of `id` did. Call only after its
    /// transaction has committed.
    ///
    /// The producer first forgets the record. Under the `memory` transport it
    /// then gets an `Unlinked` event for each edge withdrawn, and a `Deleted`
    /// one if the record was live. Under `outbox` those are already rows,
    /// written with the erasure.
    pub fn announce(&self, id: Uuid, events: &dyn EventProducer) {
        events.forget(id);
        if transport().is_outbox() {
            return;
        }
        let timestamp = chrono::Utc::now();
        let unlinked = self
            .unlinked
            .iter()
            .map(|&unlinked_id| WorkerEvent::Unlinked {
                worker_id: id,
                unlinked_id,
                timestamp,
            });
        let deleted = self.was_live.then_some(WorkerEvent::Deleted {
            worker_id: id,
            timestamp,
        });
        for event in unlinked.chain(deleted) {
            if let Err(error) = events.publish(event) {
                tracing::warn!(%id, %error, "failed to publish an erasure's in-memory event");
            }
        }
    }
}

/// Under the `outbox` transport, enqueue what an erasure of `id` did on its
/// transaction: `unlinked` for each edge in `withdrawn`, then `deleted` if the
/// record was live. Every row has the tombstone name. Run it after the outbox
/// is cleared, which would delete or rewrite these rows too.
async fn enqueue_events(
    db: &mut PgConnection,
    id: Uuid,
    withdrawn: &[entity_links::Model],
    was_live: bool,
    actor: Option<&str>,
) -> crate::Result<()> {
    if !transport().is_outbox() {
        return Ok(());
    }
    let erased = erased_worker(id);
    let mut events = Vec::new();
    for link in withdrawn {
        events.push(link_envelope(&erased, link, actor, EventKind::Unlinked)?);
    }
    if was_live {
        events.push(Envelope {
            actor: actor.map(str::to_string),
            ..Envelope::for_event(&erased, EventKind::Deleted)
        });
    }
    for mut event in events {
        event.name = TOMBSTONE_NAME.to_string();
        OutboxInsert::from_envelope(&event, OffsetDateTime::now_utc())?
            .insert_on(&mut *db)
            .await?;
    }
    Ok(())
}

/// Delete every row hanging off a worker, returning how many went.
///
/// Split out so [`erase`] stays readable now that it also clears three
/// digest columns. The table list is the security boundary — a table
/// missing from it is personal data that survives an erasure — so it
/// lives next to the constant that defines it.
///
/// # Errors
///
/// Propagates any delete error.
async fn destroy_child_rows(db: &mut PgConnection, id: Uuid) -> crate::Result<u64> {
    let mut deleted = 0;
    for table in CHILD_TABLES {
        deleted += crate::db::erasure::delete_child_rows(db, table, id).await?;
    }
    let (telecom, contacts) = crate::db::erasure::delete_emergency_contacts(db, id).await?;
    deleted += telecom + contacts;

    Ok(deleted)
}

/// Erase one worker: destroy the child rows, scrub the parent row, write
/// back a tombstone name, withdraw cross-service links, redact the audit
/// content, and append a chained `erased` audit row.
///
/// Runs on the caller's connection or transaction; pass a
/// `&DatabaseTransaction` to make the writes atomic. **Do**: the child
/// deletes and the parent scrub are separate statements, and a failure
/// between them would leave a record with no names and un-scrubbed
/// demographics.
///
/// Idempotent: erasing an already-erased or unknown id still sweeps any
/// audit content, events and links held about it, because a subject's right
/// does not lapse when the record is soft-deleted.
///
/// Records merged with this one are named in
/// [`ErasureOutcome::also_held_by`], not erased (UPD-4). After the commit the
/// caller also calls [`ErasureOutcome::announce`].
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if any statement fails.
pub async fn erase(
    db: &mut PgConnection,
    id: Uuid,
    actor: Option<&str>,
    ctx: &AccessContext,
    audit: &crate::db::AuditLogRepository,
) -> crate::Result<ErasureOutcome> {
    erase_with_basis(db, id, actor, ctx, audit, "gdpr_art17", None).await
}

/// Erase one worker with an explicit legal basis (e.g. `"gdpr_art17"` or
/// `"retention_policy"`) and optional rule name recorded on the chained
/// `erased` audit row (`NW-13`).
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if any statement fails.
pub async fn erase_with_basis(
    db: &mut PgConnection,
    id: Uuid,
    actor: Option<&str>,
    ctx: &AccessContext,
    audit: &crate::db::AuditLogRepository,
    basis: &str,
    retention_rule: Option<&str>,
) -> crate::Result<ErasureOutcome> {
    let existing = crate::db::erasure::worker_activity(db, id).await?;
    let (was_active, was_live) = existing.unwrap_or_default();
    let found = existing.is_some();
    let also_held_by = crate::db::erasure::also_held_by(db, id).await?;

    let assessment_ids = crate::db::erasure::assessment_ids(db, id).await?;
    let child_rows_deleted = destroy_child_rows(db, id).await?;

    if found {
        crate::db::erasure::scrub_worker(db, id, TOMBSTONE_GENDER, actor).await?;
        crate::db::erasure::insert_tombstone_name(db, id, TOMBSTONE_NAME).await?;
        // AUD-C14: over the finished tombstone, which holds no erased
        // content, so the record still verifies and an edit to it shows.
        crate::db::repositories::stamp_digests(&mut *db, id).await?;
    }

    let withdrawn = crate::db::erasure::withdraw_links(db, id).await?;
    let link_ids = crate::db::erasure::blank_link_roles(db, id).await?;
    crate::db::erasure::clear_review_evidence(db, id).await?;
    let outbox_rows_cleared = crate::db::erasure::clear_outbox(db, id, TOMBSTONE_NAME).await?;
    enqueue_events(db, id, &withdrawn, was_live, actor).await?;

    crate::db::audit::lock_chain(&mut *db).await?;
    let mut audit_rows_redacted = audit.redact_for_entity(&mut *db, id).await?;
    // A link's or an assessment's audit rows are filed under its own id.
    for sub_id in link_ids.into_iter().chain(assessment_ids) {
        audit_rows_redacted += audit.redact_for_entity(&mut *db, sub_id).await?;
    }
    let outcome = ErasureOutcome {
        id: id.to_string(),
        was_active,
        child_rows_deleted,
        audit_rows_redacted,
        links_withdrawn: withdrawn.len() as u64,
        outbox_rows_cleared,
        also_held_by: also_held_by.iter().map(Uuid::to_string).collect(),
        payload_erased: found,
        irreversible: true,
        was_live,
        unlinked: withdrawn
            .iter()
            .filter_map(|link| link.to_ref.parse::<EntityRef>().ok())
            .map(|to| to.id)
            .collect(),
    };

    audit
        .log_erasure(
            &mut *db,
            id,
            actor,
            ctx.client,
            erasure_context(ctx, &outcome, basis, retention_rule),
            ctx.is_disclosure(),
        )
        .await?;

    Ok(outcome)
}

/// The context JSON recorded on the `erased` row: the caller's declared
/// access context plus what the erasure actually did.
fn erasure_context(
    ctx: &AccessContext,
    outcome: &ErasureOutcome,
    basis: &str,
    retention_rule: Option<&str>,
) -> serde_json::Value {
    let mut context = ctx.to_json();
    if let Some(map) = context.as_object_mut() {
        map.insert("erasure_basis".to_string(), basis.into());
        if let Some(rule) = retention_rule {
            map.insert("retention_rule".to_string(), rule.into());
        }
        map.insert(
            "audit_rows_redacted".to_string(),
            outcome.audit_rows_redacted.into(),
        );
        map.insert(
            "child_rows_deleted".to_string(),
            outcome.child_rows_deleted.into(),
        );
        map.insert(
            "links_withdrawn".to_string(),
            outcome.links_withdrawn.into(),
        );
        map.insert(
            "outbox_rows_cleared".to_string(),
            outcome.outbox_rows_cleared.into(),
        );
        map.insert(
            "also_held_by".to_string(),
            outcome.also_held_by.len().into(),
        );
        map.insert("irreversible".to_string(), true.into());
    }
    context
}

#[cfg(test)]
mod tests {
    use super::*;

    fn an_outcome() -> ErasureOutcome {
        ErasureOutcome {
            id: Uuid::nil().to_string(),
            was_active: true,
            child_rows_deleted: 3,
            audit_rows_redacted: 0,
            links_withdrawn: 0,
            outbox_rows_cleared: 0,
            also_held_by: Vec::new(),
            payload_erased: true,
            irreversible: true,
            was_live: true,
            unlinked: Vec::new(),
        }
    }

    /// The tombstone name is unmistakable — an operator scanning a list
    /// must not read it as a real worker.
    #[test]
    fn tombstone_name_is_unmistakable() {
        assert!(TOMBSTONE_NAME.starts_with('('));
        assert!(TOMBSTONE_NAME.contains("erased"));
        assert!(!TOMBSTONE_NAME.trim().is_empty());
    }

    /// The tombstone gender is one the schema's check constraint admits,
    /// and is the honest value: after erasure the service does not know.
    #[test]
    fn tombstone_gender_is_a_valid_unknown() {
        assert_eq!(TOMBSTONE_GENDER, "unknown");
    }

    /// Every table naming a worker is swept, including
    /// `worker_assessments` — psychometric results are the most sensitive
    /// data this service holds. The list is the security
    /// boundary — a table missing from it is personal data that survives
    /// an erasure — so its contents are pinned rather than left to drift.
    #[test]
    fn every_worker_owned_table_is_swept() {
        for table in [
            "worker_names",
            "worker_identifiers",
            "worker_addresses",
            "worker_contacts",
            "worker_documents",
            "worker_photos",
            "worker_links",
            "worker_match_scores",
            "worker_assessments",
        ] {
            assert!(
                CHILD_TABLES.contains(&table),
                "{table} holds personal data but is not swept on erasure"
            );
        }
        // The emergency-contact pair is swept separately (they key off the
        // contact, not the worker), so they must NOT be in this list or
        // the generated `WHERE worker_id = $1` would be invalid SQL.
        assert!(!CHILD_TABLES.contains(&"worker_emergency_contact_telecom"));
        assert!(!CHILD_TABLES.contains(&"worker_emergency_contacts"));
    }

    /// The erasure context records the legal basis, the scale of the
    /// destruction, and its irreversibility — on top of the caller's own
    /// declared context.
    #[test]
    fn erasure_context_records_basis_and_scale() {
        let ctx = AccessContext::from_parts(Some("care"), None, None);
        let outcome = ErasureOutcome {
            audit_rows_redacted: 42,
            child_rows_deleted: 7,
            links_withdrawn: 1,
            outbox_rows_cleared: 5,
            also_held_by: vec![Uuid::nil().to_string(); 2],
            ..an_outcome()
        };
        let json = erasure_context(&ctx, &outcome, "gdpr_art17", None);
        assert_eq!(json["erasure_basis"], "gdpr_art17");
        assert_eq!(json["audit_rows_redacted"], 42);
        assert_eq!(json["child_rows_deleted"], 7);
        assert_eq!(json["links_withdrawn"], 1);
        assert_eq!(json["outbox_rows_cleared"], 5);
        assert_eq!(json["also_held_by"], 2, "the count, not the ids");
        assert_eq!(json["irreversible"], true);
        assert_eq!(json["purpose_of_use"], "care");
        assert!(json.get("retention_rule").is_none());

        let scheduled = erasure_context(
            &ctx,
            &an_outcome(),
            "retention_schedule",
            Some("inactive_days"),
        );
        assert_eq!(scheduled["erasure_basis"], "retention_schedule");
        assert_eq!(scheduled["retention_rule"], "inactive_days");
    }

    /// The outcome always states irreversibility, so an API consumer
    /// cannot mistake erasure for the reversible soft delete.
    #[test]
    fn outcome_always_states_irreversibility() {
        let json = serde_json::to_value(an_outcome()).expect("serialize");
        assert_eq!(json["irreversible"], true);
    }
}
