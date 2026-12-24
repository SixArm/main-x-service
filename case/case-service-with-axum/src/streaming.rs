//! Event stream — Phases 1 & 2 of the durable event bus.
//!
//! Every CRUD/merge action publishes a canonical [`Envelope`]. Two
//! transports sit behind the [`EventTransport`] selector (config
//! `CASE_EVENT_TRANSPORT`, default `memory`; see
//! [`agents/share/event-bus.md`](../../../agents/share/event-bus.md) §7):
//!
//! - **`memory`** (Phase 1, default) — a process-wide ring buffer behind
//!   the [`EventPublisher`] seam / [`InMemoryPublisher`]. Behaviour is
//!   identical to the original free-function ring buffer; no DB, no tx.
//! - **`outbox`** (Phase 2) — the [`OutboxPublisher`] inserts one
//!   `event_outbox` row **on the handler's transaction**, so the entity
//!   write and its event commit or roll back together (no committed
//!   change without its event, and vice versa). The transaction-aware
//!   write+emit path is exposed as [`create_and_emit`] /
//!   [`update_on`] / [`delete_on`] / [`merge_on`], which
//!   both the native and FHIR controllers call so neither has to know the
//!   transport. Phase 3 (the Fluvio relay worker) is roadmap.
//!
//! The operator endpoint `GET /api/cases/events/recent` returns the flat
//! [`EventView`] projection (`{kind, pid, name, seq}`), a frozen wire
//! shape consumed by the front-end — served from the ring buffer
//! (`memory`) or the outbox (`outbox`) via [`recent_events`], identically.
//!
//! In axa there is no per-request shared state for this, so the buffer
//! is a `OnceLock`-initialised global.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use axa::postgres_sqlx::Db;
use case_matcher::Case;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::compliance::erasure::TOMBSTONE_TITLE;
use crate::models::ModelResult;
use crate::models::audit_logs::Model as AuditModel;
use crate::models::cases::Model as CaseModel;
use crate::models::entity_links::{Model as EntityLinkModel, NewEdge};
use crate::models::event_outbox::{Model as OutboxRow, OutboxInsert};

/// Envelope schema version (§4). Bumped only on a breaking change to the
/// envelope shape; additive fields do not bump it.
pub const SCHEMA_VERSION: u32 = 1;

/// The `snake_case` entity name carried by every envelope (§4).
pub const ENTITY: &str = "case";

/// Serde default for [`Envelope::entity`] (it is never read from input).
fn default_entity() -> &'static str {
    ENTITY
}

/// The kind of change that occurred.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    /// A record was created.
    Created,
    /// A record was updated.
    Updated,
    /// A record was soft-deleted.
    Deleted,
    /// A duplicate was merged into this (surviving) record.
    Merged,
    /// A cross-service outbound edge was asserted (`entity_links` write —
    /// `agents/share/cross-service-linking.md` §4.2). The edge detail
    /// rides in the envelope's [`Envelope::data`].
    Linked,
    /// A cross-service outbound edge was withdrawn (soft-deleted).
    Unlinked,
}

/// The canonical, versioned event envelope (event-bus design §4).
///
/// One shape across every entity and every transport. Phase 1 carries
/// the identity, ordering, and operator-label fields; `occurred_at` and
/// the full-record `data` snapshot arrive at the outbox stage (Phase 2),
/// so they are intentionally absent here (adding them is additive and
/// does not bump [`SCHEMA_VERSION`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    /// Idempotency / dedup key, end to end (UUID v4).
    pub event_id: Uuid,
    /// Envelope schema version; always [`SCHEMA_VERSION`] in Phase 1.
    pub schema_version: u32,
    /// The `snake_case` entity name; always [`ENTITY`] for this crate.
    /// It is a `&'static str` (the compile-time constant), so on the wire
    /// it serializes verbatim and on the way back in it is filled from
    /// the constant rather than borrowed from the input — a `&'static
    /// str` cannot borrow a runtime string.
    #[serde(skip_deserializing, default = "default_entity")]
    pub entity: &'static str,
    /// The kind of change.
    pub kind: EventKind,
    /// The record's public id.
    pub pid: String,
    /// Per-process monotonic sequence number.
    pub seq: u64,
    /// The user pid from the bearer token, when known.
    pub actor: Option<String>,
    /// The record's denormalised label at the time of the event.
    pub name: String,
    /// Optional structured event detail. Absent (and omitted from the
    /// wire) for the CRUD events, so their shape is byte-identical to
    /// before; carries the cross-service edge detail (§4.2) on
    /// `linked`/`unlinked`. Additive — does not bump [`SCHEMA_VERSION`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    /// On `merged`, the pid of the record merged into `pid`. The link-graph
    /// aggregator refuses a `merged` event without it, and uses it to move
    /// that record's edges. Omitted from every other event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_from: Option<String>,
}

/// The operator-facing projection of an [`Envelope`] (§4).
///
/// This is the exact wire shape of `GET /api/cases/events/recent`: the
/// flat `{kind, pid, name, seq}` an operator sees. It is deliberately a
/// strict subset of the envelope so the durable-bus internals can evolve
/// without changing the operator API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventView {
    /// The kind of change.
    pub kind: EventKind,
    /// The record's public id.
    pub pid: String,
    /// The record's denormalised label at the time of the event.
    pub name: String,
    /// Per-process monotonic sequence number.
    pub seq: u64,
}

impl From<&Envelope> for EventView {
    fn from(env: &Envelope) -> Self {
        Self {
            kind: env.kind,
            pid: env.pid.clone(),
            name: env.name.clone(),
            seq: env.seq,
        }
    }
}

/// The publisher seam (event-bus design §5).
///
/// Phase 1 ships the synchronous [`InMemoryPublisher`]; the durable
/// `OutboxPublisher` (Phase 2) and the Fluvio relay (Phase 3) slot in
/// behind the same trait without touching call sites.
pub trait EventPublisher: Send + Sync {
    /// Publish an event to the stream. Never fails the caller.
    fn publish(&self, env: Envelope);
    /// The most recent events (newest last), capped at `limit`, as the
    /// operator projection (§4).
    fn recent(&self, limit: usize) -> Vec<EventView>;
}

const CAPACITY: usize = 1000;

/// The in-memory ring-buffer publisher: today's behaviour, behind the
/// [`EventPublisher`] seam. Default for tests and single-node dev.
#[derive(Debug, Default)]
pub struct InMemoryPublisher {
    buffer: Mutex<VecDeque<Envelope>>,
}

impl InMemoryPublisher {
    /// Replace the label of every buffered event about `pid` with `name`,
    /// and clear an edge's free-text `role`: the buffer's half of an
    /// erasure. A poisoned lock is recovered, not skipped, or the title
    /// would stay readable.
    fn relabel(&self, pid: &str, name: &str) {
        let mut buf = self
            .buffer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for env in buf.iter_mut().filter(|env| env.pid == pid) {
            env.name = name.to_string();
            if let Some(role) = env.data.as_mut().and_then(|data| data.get_mut("role")) {
                *role = serde_json::Value::Null;
            }
        }
    }

    /// Create an empty publisher.
    #[must_use]
    pub fn new() -> Self {
        Self {
            buffer: Mutex::new(VecDeque::with_capacity(CAPACITY)),
        }
    }
}

impl EventPublisher for InMemoryPublisher {
    /// Push an envelope; if the lock is poisoned the event is dropped
    /// (the audit log is the durable record).
    fn publish(&self, env: Envelope) {
        if let Ok(mut buf) = self.buffer.lock() {
            if buf.len() == CAPACITY {
                buf.pop_front();
            }
            buf.push_back(env);
        }
    }

    fn recent(&self, limit: usize) -> Vec<EventView> {
        self.buffer.lock().map_or_else(
            |_| Vec::new(),
            |buf| {
                buf.iter()
                    .rev()
                    .take(limit)
                    .rev()
                    .map(EventView::from)
                    .collect()
            },
        )
    }
}

/// The process-wide publisher (Phase 1: in-memory).
fn publisher() -> &'static InMemoryPublisher {
    static PUB: OnceLock<InMemoryPublisher> = OnceLock::new();
    PUB.get_or_init(InMemoryPublisher::new)
}

fn next_seq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Build an [`Envelope`] for a change, assigning a fresh `event_id` and
/// the next per-process `seq`. Carries no structured [`Envelope::data`]
/// (the CRUD events); see [`envelope_with_data`] for the
/// `linked`/`unlinked` events.
fn envelope(kind: EventKind, pid: &str, name: &str, actor: Option<&str>) -> Envelope {
    Envelope {
        event_id: Uuid::new_v4(),
        schema_version: SCHEMA_VERSION,
        entity: ENTITY,
        kind,
        pid: pid.to_string(),
        seq: next_seq(),
        actor: actor.map(str::to_string),
        name: name.to_string(),
        data: None,
        merged_from: None,
    }
}

/// The `merged` envelope for the surviving `pid`, naming the record merged
/// into it.
fn merge_envelope(pid: &str, name: &str, actor: Option<&str>, merged_from: Uuid) -> Envelope {
    Envelope {
        merged_from: Some(merged_from.to_string()),
        ..envelope(EventKind::Merged, pid, name, actor)
    }
}

/// Build an [`Envelope`] carrying structured [`Envelope::data`] — the
/// cross-service edge detail on `linked`/`unlinked` (§4.2).
fn envelope_with_data(
    kind: EventKind,
    pid: &str,
    name: &str,
    actor: Option<&str>,
    data: serde_json::Value,
) -> Envelope {
    Envelope {
        data: Some(data),
        ..envelope(kind, pid, name, actor)
    }
}

/// Publish an event to the in-memory stream with no known actor.
///
/// Back-compat shim over [`publish_with_actor`]; never fails.
pub fn publish(kind: EventKind, pid: &str, name: &str) {
    publish_with_actor(kind, pid, name, None);
}

/// Publish an event to the in-memory stream, recording the `actor`
/// (the verified caller `sub`) when a bearer token was presented.
/// Never fails; if the lock is poisoned the event is dropped (the audit
/// log is the durable record).
pub fn publish_with_actor(kind: EventKind, pid: &str, name: &str, actor: Option<&str>) {
    publisher().publish(envelope(kind, pid, name, actor));
}

/// The most recent events (newest last), capped at `limit`, as the
/// operator projection consumed by `/events/recent`.
#[must_use]
pub fn recent(limit: usize) -> Vec<EventView> {
    publisher().recent(limit)
}

/// Which event transport is active (event-bus.md §7). `memory` is the
/// default and today's behaviour; `outbox` durably enqueues each event on
/// the entity mutation's transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventTransport {
    /// Process-wide ring buffer; no DB, no transaction (default).
    Memory,
    /// Transactional outbox: an `event_outbox` row per event, written on
    /// the handler's transaction (Phase 2).
    Outbox,
}

impl EventTransport {
    /// Parse the `CASE_EVENT_TRANSPORT` value. `outbox` selects the
    /// outbox; `memory` and **any unrecognised value** fall back to
    /// `memory` (fail-safe to today's behaviour), case-insensitively.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "outbox" => Self::Outbox,
            _ => Self::Memory,
        }
    }

    /// Whether the outbox transport is selected.
    #[must_use]
    pub const fn is_outbox(self) -> bool {
        matches!(self, Self::Outbox)
    }
}

/// The process-wide transport, read once from `CASE_EVENT_TRANSPORT` and
/// cached (mirrors the auth `REQUIRE_AUTH` env pattern). Unset or
/// unrecognised ⇒ [`EventTransport::Memory`].
#[must_use]
pub fn transport() -> EventTransport {
    static TRANSPORT: OnceLock<EventTransport> = OnceLock::new();
    *TRANSPORT.get_or_init(|| {
        std::env::var("CASE_EVENT_TRANSPORT")
            .map_or(EventTransport::Memory, |v| EventTransport::parse(&v))
    })
}

/// The transactional-outbox publisher (event-bus.md §5), sitting alongside
/// [`InMemoryPublisher`]. Unlike the ring buffer, its `publish` is async
/// and takes a connection, so it can run **inside the handler's
/// transaction** — the outbox guarantee. It holds no state (the durable
/// store is Postgres), so it is a unit type.
#[derive(Debug, Clone, Copy, Default)]
pub struct OutboxPublisher;

impl OutboxPublisher {
    /// Insert one `event_outbox` row for `env` **on `db`**. Pass the open
    /// transaction (`&mut *txn`) to share the entity mutation's commit
    /// boundary. `occurred_at` is stamped now (the Phase-1 envelope has no
    /// wall-clock time).
    ///
    /// # Errors
    ///
    /// When the envelope pid is not a UUID, or the insert fails.
    pub async fn publish(self, db: impl Into<Db<'_>>, env: &Envelope) -> ModelResult<()> {
        let insert = OutboxInsert::from_envelope(env, chrono::Utc::now().into())?;
        insert.insert_on(db).await?;
        Ok(())
    }

    /// The most recent outbox rows, newest first, projected to
    /// [`EventView`] (drives `/events/recent` under the `outbox`
    /// transport).
    ///
    /// # Errors
    ///
    /// When the query fails.
    pub async fn recent(self, db: &PgPool, limit: usize) -> ModelResult<Vec<EventView>> {
        OutboxRow::recent(db, u64::try_from(limit).unwrap_or(u64::MAX)).await
    }
}

/// Recent events for the operator endpoint, from whichever transport is
/// active: the ring buffer (`memory`) or the outbox table (`outbox`). The
/// wire shape — a `Vec<EventView>` — is identical either way.
///
/// # Errors
///
/// When the outbox query fails (`memory` never errors).
pub async fn recent_events(db: &PgPool, limit: usize) -> ModelResult<Vec<EventView>> {
    match transport() {
        EventTransport::Memory => Ok(recent(limit)),
        EventTransport::Outbox => OutboxPublisher.recent(db, limit).await,
    }
}

/// Best-effort audit on the pooled connection — the `memory`-transport
/// side channel. A failure is logged, never fatal: the request already
/// succeeded and audit is secondary here. (Under `outbox` the audit row
/// is written *inside* the transaction instead — `AuditModel::record(&mut *txn,
/// …)?` — so entity + event + audit commit or roll back together, per
/// `event-bus.md` §3.)
async fn audit_best_effort(
    db: &PgPool,
    entity_pid: Uuid,
    action: &str,
    actor: Option<&str>,
    snapshot: Option<serde_json::Value>,
) {
    if let Err(err) = AuditModel::record(db, entity_pid, action, actor, snapshot).await {
        tracing::warn!(error = %err, action, "failed to write audit log");
    }
}

/// Run a blocking index write on the blocking pool. The write waits for the
/// writer lock and commits to disk, which must not hold a runtime thread
/// (AUD-M21).
async fn off_runtime(
    write: impl FnOnce() -> crate::search::Result<()> + Send + 'static,
) -> Result<(), String> {
    match tokio::task::spawn_blocking(write).await {
        Ok(result) => result.map_err(|err| err.to_string()),
        Err(err) => Err(err.to_string()),
    }
}

/// Add (or replace) a record in the full-text index, best-effort.
///
/// Deliberately **after** the database write and never fatal: the row is
/// already committed, and failing the request would tell the caller
/// their write did not happen when it did. Logged at `ERROR` because the
/// consequence — a live case invisible to search, and so invisible to
/// the duplicate detector that blocks on the index — is silent until
/// someone notices a missing hit. The repair is
/// `cargo run -- task search_reindex`.
async fn index_best_effort(pid: Uuid, case: &Case) {
    let Some(engine) = crate::search::engine() else {
        return;
    };
    let case = case.clone();
    if let Err(err) = off_runtime(move || engine.index_case(pid, &case)).await {
        crate::metrics::Metrics::global()
            .case_search_index_failures_total
            .inc();
        tracing::error!(%pid, error = %err, "failed to index case; search will miss it until reindex");
    }
}

/// Remove a record from the full-text index, best-effort (same posture
/// as [`index_best_effort`]). Called on soft-delete and on the duplicate
/// side of a merge, so a retired case stops being a search hit, and after
/// an erasure (CS-E1), so the erased content leaves the index too.
pub(crate) async fn deindex_best_effort(pid: Uuid) {
    let Some(engine) = crate::search::engine() else {
        return;
    };
    if let Err(err) = off_runtime(move || engine.delete_case(pid)).await {
        crate::metrics::Metrics::global()
            .case_search_index_failures_total
            .inc();
        tracing::error!(%pid, error = %err, "failed to remove case from index");
    }
}

/// What a write made on a caller's transaction still owes once that
/// transaction commits: under `memory`, the event and the best-effort
/// audit row; under both transports, the search index. Returned by
/// [`create_on`], [`update_on`] and [`delete_on`].
///
/// None of it may happen before the commit. An event or an index entry
/// for a row a rolled-back transaction never wrote would advertise a
/// record that does not exist; under `outbox` the event and audit rows
/// are already on the transaction, so only the index is left.
#[must_use = "run it once the caller's transaction has committed"]
pub struct AfterCommit {
    /// The event to publish under `memory`.
    kind: EventKind,
    /// The audit action to record under `memory`.
    action: &'static str,
    /// The written row's pid.
    pid: Uuid,
    /// The written row's title, the envelope's label.
    title: String,
    /// The written row's payload, the audit snapshot; none for a delete.
    snapshot: Option<serde_json::Value>,
    /// The acting user, if any.
    actor: Option<String>,
    /// The case as written, for the search index; none for a delete,
    /// which takes it out of the index.
    case: Option<Case>,
}

impl AfterCommit {
    /// Run the side effects. Call only after the transaction the write
    /// was made on has committed; dropping it on a rollback is correct.
    pub async fn run(self, db: &PgPool) {
        if !transport().is_outbox() {
            let actor = self.actor.as_deref();
            publish_with_actor(self.kind, &self.pid.to_string(), &self.title, actor);
            audit_best_effort(db, self.pid, self.action, actor, self.snapshot).await;
        }
        match &self.case {
            Some(case) => index_best_effort(self.pid, case).await,
            None => deindex_best_effort(self.pid).await,
        }
    }
}

/// Insert a case on the caller's open transaction `conn`, with its
/// `Created` outbox and audit rows on the same transaction under
/// `outbox`. The caller commits, then runs the returned [`AfterCommit`].
///
/// This is what lets a caller hold a lock across the write: the bulk
/// import takes its stable-key advisory lock (SEC-B3) on `conn` before
/// its lookup, and the row, the event and the audit row then commit with
/// the lock still held.
///
/// # Errors
///
/// When the insert, or (for `outbox`) the outbox or audit insert, fails.
pub async fn create_on(
    conn: &mut PgConnection,
    case: &Case,
    actor: Option<&str>,
) -> ModelResult<(CaseModel, AfterCommit)> {
    let model = CaseModel::create(&mut *conn, case).await?;
    if transport().is_outbox() {
        let env = envelope(
            EventKind::Created,
            &model.pid.to_string(),
            &model.title,
            actor,
        );
        OutboxPublisher.publish(&mut *conn, &env).await?;
        AuditModel::record(
            &mut *conn,
            model.pid,
            "created",
            actor,
            Some(model.data.clone()),
        )
        .await?;
    }
    let after = AfterCommit {
        kind: EventKind::Created,
        action: "created",
        pid: model.pid,
        title: model.title.clone(),
        snapshot: Some(model.data.clone()),
        actor: actor.map(str::to_string),
        case: Some(case.clone()),
    };
    Ok((model, after))
}

/// Replace a case's payload on the caller's open transaction `conn`,
/// with its `Updated` outbox and audit rows on the same transaction under
/// `outbox` (see [`create_on`]). Consumes the fetched `model`, which a
/// caller that authorizes on it reads with [`CaseModel::lock_live`] on
/// `conn`, so the row decided on is the row replaced.
///
/// # Errors
///
/// When the update, or (for `outbox`) the outbox or audit insert, fails.
pub async fn update_on(
    conn: &mut PgConnection,
    model: CaseModel,
    case: &Case,
    actor: Option<&str>,
) -> ModelResult<(CaseModel, AfterCommit)> {
    let updated = model.update_data(&mut *conn, case).await?;
    if transport().is_outbox() {
        let env = envelope(
            EventKind::Updated,
            &updated.pid.to_string(),
            &updated.title,
            actor,
        );
        OutboxPublisher.publish(&mut *conn, &env).await?;
        AuditModel::record(
            &mut *conn,
            updated.pid,
            "updated",
            actor,
            Some(updated.data.clone()),
        )
        .await?;
    }
    let after = AfterCommit {
        kind: EventKind::Updated,
        action: "updated",
        pid: updated.pid,
        title: updated.title.clone(),
        snapshot: Some(updated.data.clone()),
        actor: actor.map(str::to_string),
        case: Some(case.clone()),
    };
    Ok((updated, after))
}

/// Create a case and emit its `Created` event, atomically under the
/// active transport: [`create_on`] on a transaction of its own, then the
/// [`AfterCommit`] side effects. `memory`: the row commits, then the
/// event goes to the ring buffer and the audit row is written
/// best-effort. `outbox`: the row, the `event_outbox` row **and** the
/// audit row commit together, so a crash can never persist one without
/// the others. The index follows the commit either way.
///
/// # Errors
///
/// When the insert (or, for `outbox`, the outbox / audit insert) fails;
/// the transaction rolls back all writes on any error.
pub async fn create_and_emit(
    db: &PgPool,
    case: &Case,
    actor: Option<&str>,
) -> ModelResult<CaseModel> {
    let mut txn = db.begin().await?;
    let (model, after) = create_on(&mut txn, case, actor).await?;
    txn.commit().await?;
    after.run(db).await;
    Ok(model)
}

/// Soft-delete a case on the caller's open transaction `conn`, with its
/// `Deleted` outbox and audit rows on the same transaction under `outbox`
/// (see [`create_on`]).
///
/// `model` must have been read with [`CaseModel::lock_live`] on `conn`, so
/// the row decided on is the row deleted, and the digest covers its latest
/// payload.
///
/// # Errors
///
/// [`ModelError::EntityNotFound`] when the case is no longer live;
/// otherwise when the soft-delete (or, for `outbox`, the outbox / audit
/// insert) fails.
///
/// [`ModelError::EntityNotFound`]: crate::models::ModelError::EntityNotFound
pub async fn delete_on(
    conn: &mut PgConnection,
    model: CaseModel,
    actor: Option<&str>,
) -> ModelResult<AfterCommit> {
    let deleted = model.soft_delete(&mut *conn).await?;
    if transport().is_outbox() {
        let env = envelope(
            EventKind::Deleted,
            &deleted.pid.to_string(),
            &deleted.title,
            actor,
        );
        OutboxPublisher.publish(&mut *conn, &env).await?;
        AuditModel::record(&mut *conn, deleted.pid, "deleted", actor, None).await?;
    }
    Ok(AfterCommit {
        kind: EventKind::Deleted,
        action: "deleted",
        pid: deleted.pid,
        title: deleted.title,
        snapshot: None,
        actor: actor.map(str::to_string),
        case: None,
    })
}

/// What [`merge_on`] still owes once the caller's transaction commits:
/// under `memory`, the events and the best-effort audit rows; under both
/// transports, the search index.
#[must_use = "run it once the caller's transaction has committed"]
pub struct AfterMerge {
    /// The survivor as stored.
    merged: CaseModel,
    /// The survivor's payload, for the search index.
    merged_case: Case,
    /// The retired duplicate's pid.
    dup_pid: Uuid,
    /// One event and audit row per write, in order: the envelope, its
    /// record, the audit action and the snapshot.
    events: Vec<(Envelope, Uuid, &'static str, Option<serde_json::Value>)>,
    /// The acting user, if any.
    actor: Option<String>,
}

impl AfterMerge {
    /// Run the side effects. Call only after the merge has committed;
    /// dropping it on a rollback is correct.
    pub async fn run(self, db: &PgPool) {
        if !transport().is_outbox() {
            for (env, pid, action, snapshot) in self.events {
                publisher().publish(env);
                audit_best_effort(db, pid, action, self.actor.as_deref(), snapshot).await;
            }
        }
        // The survivor absorbed the duplicate's title and identifiers, so
        // it is re-indexed with the merged payload; the duplicate is
        // soft-deleted and leaves the index. Doing only one of the two
        // would let a merged pair keep matching as two records.
        index_best_effort(self.merged.pid, &self.merged_case).await;
        deindex_best_effort(self.dup_pid).await;
    }
}

/// Fold a duplicate into a survivor on the caller's open transaction
/// `conn`, with the events (`Merged` on the survivor, `Deleted` on the
/// duplicate, then one per cross-service edge) and their audit rows on the
/// same transaction under `outbox`. The caller writes the merge-history
/// row, commits, then runs the returned [`AfterMerge`].
///
/// `main` and `duplicate` must have been read with
/// [`CaseModel::lock_live`] on `conn`, in pid order, and `merged_case`
/// folded from them: an edit committed after an unlocked read would be
/// lost from the survivor, or the merge written into a retired one.
///
/// # Errors
///
/// When either write (or, for `outbox`, an outbox / audit insert) fails.
pub async fn merge_on(
    conn: &mut PgConnection,
    main: CaseModel,
    duplicate: CaseModel,
    merged_case: &Case,
    actor: Option<&str>,
) -> ModelResult<(CaseModel, AfterMerge)> {
    let (dup_pid, dup_title) = (duplicate.pid, duplicate.title.clone());
    let merged = main.update_data(&mut *conn, merged_case).await?;
    duplicate.soft_delete(&mut *conn).await?;
    let (moved, withdrawn) =
        EntityLinkModel::move_to_survivor(&mut *conn, dup_pid, merged.pid).await?;
    let (main_id, duplicate_id) = (merged.pid.to_string(), dup_pid.to_string());
    let mut events = vec![
        (
            merge_envelope(&main_id, &merged.title, actor, dup_pid),
            merged.pid,
            "merged",
            Some(merged.data.clone()),
        ),
        (
            envelope(EventKind::Deleted, &duplicate_id, &dup_title, actor),
            dup_pid,
            "merged_into",
            None,
        ),
    ];
    // One event per edge, after the merge's own, so consumers see the
    // merge first. Each carries the title of the case it is about, so an
    // erasure of that case finds every event naming it.
    for link in &moved {
        let data = edge_data(link);
        let env = envelope_with_data(
            EventKind::Linked,
            &main_id,
            &merged.title,
            actor,
            data.clone(),
        );
        events.push((env, merged.pid, "linked", Some(data)));
    }
    for link in &withdrawn {
        let data = unlink_data(link);
        let env = envelope_with_data(
            EventKind::Unlinked,
            &duplicate_id,
            &dup_title,
            actor,
            data.clone(),
        );
        events.push((env, dup_pid, "unlinked", Some(data)));
    }
    if transport().is_outbox() {
        for (env, pid, action, snapshot) in &events {
            OutboxPublisher.publish(&mut *conn, env).await?;
            AuditModel::record(&mut *conn, *pid, action, actor, snapshot.clone()).await?;
        }
    }
    let after = AfterMerge {
        merged: merged.clone(),
        merged_case: merged_case.clone(),
        dup_pid,
        events,
        actor: actor.map(str::to_string),
    };
    Ok((merged, after))
}

/// What an erasure still owes once its transaction commits.
#[must_use = "run it once the caller's transaction has committed"]
pub struct AfterErasure {
    /// The erased case's pid.
    pid: Uuid,
    /// The events to publish under `memory`.
    events: Vec<Envelope>,
}

impl AfterErasure {
    /// Blank the recent-events buffer, publish the erasure's own events
    /// under `memory`, and take the case out of the search index. Call only
    /// after the erasure has committed.
    pub async fn run(self) {
        publisher().relabel(&self.pid.to_string(), TOMBSTONE_TITLE);
        if !transport().is_outbox() {
            for env in self.events {
                publisher().publish(env);
            }
        }
        deindex_best_effort(self.pid).await;
    }
}

/// Clear the outbox of what it holds about an erased case, and announce
/// what the erasure did, on the erasure's transaction `conn`: `unlinked`
/// for each edge in `withdrawn`, then `deleted` if the case was still
/// live. Without them the link-graph aggregator would keep showing a
/// person as the subject of the case. Every label is the tombstone title.
///
/// Returns how many outbox rows were cleared. The events add no audit row
/// of their own: the `erased` row counts the edges, and a row per edge
/// would put the refs back in the trail the erasure has just redacted.
///
/// # Errors
///
/// When the sweep or an outbox insert fails.
pub(crate) async fn erase_on(
    conn: &mut PgConnection,
    pid: Uuid,
    was_active: bool,
    withdrawn: &[EntityLinkModel],
    actor: Option<&str>,
) -> ModelResult<(u64, AfterErasure)> {
    let cleared = OutboxRow::clear_for_erasure(&mut *conn, pid, TOMBSTONE_TITLE).await?;
    let id = pid.to_string();
    let mut events: Vec<Envelope> = withdrawn
        .iter()
        .map(|link| {
            envelope_with_data(
                EventKind::Unlinked,
                &id,
                TOMBSTONE_TITLE,
                actor,
                unlink_data(link),
            )
        })
        .collect();
    if was_active {
        events.push(envelope(EventKind::Deleted, &id, TOMBSTONE_TITLE, actor));
    }
    if transport().is_outbox() {
        for env in &events {
            OutboxPublisher.publish(&mut *conn, env).await?;
        }
    }
    Ok((cleared, AfterErasure { pid, events }))
}

/// The §4.2 `data` payload for a `linked` event — the full edge detail,
/// with `from_ref` reconstructed as this crate's `case:<from_pid>` URN.
fn edge_data(link: &EntityLinkModel) -> serde_json::Value {
    serde_json::json!({
        "edge_id": link.id,
        "from_ref": format!("{ENTITY}:{}", link.from_pid),
        "to_ref": link.to_ref,
        "edge_kind": link.kind,
        "role": link.role,
        "confidence": link.confidence,
        "provenance": link.provenance,
        "valid_from": link.valid_from,
        "valid_to": link.valid_to,
    })
}

/// The §4.2 `data` payload for an `unlinked` event — the edge id plus the
/// refs, so a consumer can remove the edge without re-deriving it.
fn unlink_data(link: &EntityLinkModel) -> serde_json::Value {
    serde_json::json!({
        "edge_id": link.id,
        "from_ref": format!("{ENTITY}:{}", link.from_pid),
        "to_ref": link.to_ref,
        "edge_kind": link.kind,
    })
}

/// Assert a cross-service outbound edge and emit its `linked` event,
/// atomically under the active transport (see [`create_and_emit`] for the
/// two paths). `name` is the originating case's title (the envelope's
/// denormalised label); the envelope `pid` is the case pid (`from` side)
/// and the edge detail rides in the envelope's `data` (§4.2). The upsert
/// is idempotent (§4.1), so a re-assert re-emits `linked` for the same
/// stable `edge_id`. Audits the write as the `linked` action.
///
/// # Errors
///
/// [`ModelError::EntityNotFound`] when the case is no longer live;
/// otherwise when the upsert (or, for `outbox`, the outbox / audit insert)
/// fails; the transaction rolls back all writes on any error.
///
/// [`ModelError::EntityNotFound`]: crate::models::ModelError::EntityNotFound
pub async fn link_and_emit(
    db: &PgPool,
    edge: &NewEdge,
    name: &str,
    actor: Option<&str>,
) -> ModelResult<EntityLinkModel> {
    let outbox = transport().is_outbox();
    let mut txn = db.begin().await?;
    // The case row's lock, so an edge cannot be added to a case that a
    // delete or an erasure has just retired.
    CaseModel::lock_live(&mut txn, edge.from_pid).await?;
    let link = EntityLinkModel::upsert(&mut *txn, edge).await?;
    let data = edge_data(&link);
    let env = envelope_with_data(
        EventKind::Linked,
        &edge.from_pid.to_string(),
        name,
        actor,
        data.clone(),
    );
    if outbox {
        OutboxPublisher.publish(&mut *txn, &env).await?;
        AuditModel::record(&mut *txn, edge.from_pid, "linked", actor, Some(data)).await?;
        txn.commit().await?;
    } else {
        txn.commit().await?;
        publisher().publish(env);
        audit_best_effort(db, edge.from_pid, "linked", actor, Some(data)).await;
    }
    Ok(link)
}

/// Withdraw (soft-delete) a cross-service outbound edge and emit its
/// `unlinked` event, atomically under the active transport. Consumes the
/// loaded `link`; `name` is the originating case's title. Audits the
/// withdrawal as the `unlinked` action.
///
/// # Errors
///
/// [`ModelError::EntityNotFound`] when the edge is already withdrawn;
/// otherwise when the soft-delete (or, for `outbox`, the transaction /
/// outbox / audit insert) fails.
///
/// [`ModelError::EntityNotFound`]: crate::models::ModelError::EntityNotFound
pub async fn unlink_and_emit(
    db: &PgPool,
    link: EntityLinkModel,
    name: &str,
    actor: Option<&str>,
) -> ModelResult<()> {
    let from_pid_str = link.from_pid.to_string();
    let from_pid = link.from_pid;
    let data = unlink_data(&link);
    match transport() {
        EventTransport::Memory => {
            link.soft_delete(db).await?;
            publisher().publish(envelope_with_data(
                EventKind::Unlinked,
                &from_pid_str,
                name,
                actor,
                data.clone(),
            ));
            audit_best_effort(db, from_pid, "unlinked", actor, Some(data)).await;
        }
        EventTransport::Outbox => {
            let mut txn = db.begin().await?;
            link.soft_delete(&mut *txn).await?;
            let env = envelope_with_data(
                EventKind::Unlinked,
                &from_pid_str,
                name,
                actor,
                data.clone(),
            );
            OutboxPublisher.publish(&mut *txn, &env).await?;
            AuditModel::record(&mut *txn, from_pid, "unlinked", actor, Some(data)).await?;
            txn.commit().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request-path index write waiting for the writer lock must not
    /// hold the runtime thread (AUD-M21): on this one-thread runtime the
    /// timer still fires while the write waits.
    #[tokio::test]
    async fn a_waiting_index_write_does_not_hold_the_runtime() {
        let engine = crate::search::engine().expect("search engine");
        let (locked, is_locked) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _guard = engine.hold_writer();
            locked.send(()).expect("signal");
            // The timeout frees a write that blocked this test's only thread.
            let _ = released.recv_timeout(std::time::Duration::from_secs(5));
        });
        is_locked.recv().expect("locked");

        let record = Case::new("Held");
        for removing in [false, true] {
            let write = async {
                if removing {
                    deindex_best_effort(Uuid::new_v4()).await;
                } else {
                    index_best_effort(Uuid::new_v4(), &record).await;
                }
            };
            tokio::select! {
                () = write => panic!("removing={removing}: the write held the runtime"),
                () = tokio::time::sleep(std::time::Duration::from_millis(50)) => {}
            }
        }
        release.send(()).expect("release");
        holder.join().expect("holder");
    }

    /// Compare `envelope` with the fixture link-graph's
    /// `tests/producer_contract.rs` parses, with the volatile fields fixed.
    /// `MXI_BLESS_FIXTURES=1` rewrites the fixture.
    fn assert_fixture(name: &str, envelope: &impl serde::Serialize) {
        let mut value = serde_json::to_value(envelope).expect("serialize");
        value["event_id"] = serde_json::json!("00000000-0000-4000-8000-0000000000ee");
        value["seq"] = serde_json::json!(1);
        let path = format!(
            "{}/../../link/link-graph-service-with-axum/tests/fixtures/producers/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        if std::env::var_os("MXI_BLESS_FIXTURES").is_some() {
            let text = serde_json::to_string_pretty(&value).expect("pretty");
            std::fs::write(&path, format!("{text}\n")).expect("write fixture");
        }
        let stored = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let stored: serde_json::Value = serde_json::from_str(&stored).expect("fixture JSON");
        assert_eq!(
            value, stored,
            "{name}: the event differs from link-graph's fixture"
        );
    }

    /// The wire shapes the link-graph aggregator consumes (AUD-G11).
    #[test]
    fn link_graph_contract_fixtures() {
        let at = chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z").expect("time");
        let link = EntityLinkModel {
            created_at: at,
            updated_at: at,
            id: Uuid::from_u128(0x3333_3333_3333_4333_8333_3333_3333_3333),
            from_pid: Uuid::from_u128(0x1111_1111_1111_4111_8111_1111_1111_1111),
            kind: "subject_of".to_string(),
            to_ref: "person:22222222-2222-4222-8222-222222222222".to_string(),
            role: None,
            confidence: Some(1.0),
            provenance: "operator".to_string(),
            valid_from: chrono::NaiveDate::from_ymd_opt(2026, 1, 1),
            valid_to: None,
            deleted_at: None,
        };
        let pid = link.from_pid.to_string();
        let linked = envelope_with_data(EventKind::Linked, &pid, "Example", None, edge_data(&link));
        assert_fixture("case-linked", &linked);
        let unlinked = envelope_with_data(
            EventKind::Unlinked,
            &pid,
            "Example",
            None,
            unlink_data(&link),
        );
        assert_fixture("case-unlinked", &unlinked);
        let dup = Uuid::from_u128(0x4444_4444_4444_4444_8444_4444_4444_4444);
        assert_fixture("case-merged", &merge_envelope(&pid, "Example", None, dup));
    }

    /// Pins the envelope wire contract: schema version is 1, `entity` is
    /// `"case"`, and a full serialize→deserialize round-trip preserves
    /// every field (including the `skip_deserializing` `entity`, refilled
    /// from the constant).
    #[test]
    fn envelope_serde_round_trip_and_schema_version() {
        let env = envelope(
            EventKind::Created,
            "pid-1",
            "Housing benefit appeal",
            Some("user-7"),
        );
        assert_eq!(env.schema_version, SCHEMA_VERSION);
        assert_eq!(env.schema_version, 1);
        assert_eq!(env.entity, "case");
        let json = serde_json::to_string(&env).expect("serialize envelope");
        let back: Envelope = serde_json::from_str(&json).expect("deserialize envelope");
        assert_eq!(back.event_id, env.event_id);
        assert_eq!(back.schema_version, 1);
        assert_eq!(back.entity, "case");
        assert_eq!(back.kind, EventKind::Created);
        assert_eq!(back.pid, "pid-1");
        assert_eq!(back.actor.as_deref(), Some("user-7"));
        assert_eq!(back.name, "Housing benefit appeal");
    }

    /// Pins the frozen operator projection: `EventView` serializes to
    /// exactly `{kind, pid, name, seq}` — the envelope's internal fields
    /// (`event_id`, `schema_version`, `entity`, `actor`) are not exposed.
    #[test]
    fn projection_has_exactly_the_frozen_keys() {
        let env = envelope(
            EventKind::Updated,
            "pid-9",
            "Tax credit overpayment",
            Some("user-1"),
        );
        let view = EventView::from(&env);
        let value = serde_json::to_value(&view).expect("serialize view");
        let map = value.as_object().expect("view is a JSON object");
        let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
        keys.sort_unstable();
        // The wire shape is frozen: exactly kind, pid, name, seq — the
        // envelope's event_id / schema_version / entity / actor are not
        // exposed to operators.
        assert_eq!(keys, ["kind", "name", "pid", "seq"]);
        assert_eq!(value["kind"], "updated");
        assert_eq!(value["pid"], "pid-9");
        assert_eq!(value["name"], "Tax credit overpayment");
    }

    /// A CRUD envelope carries no `data` and omits the field from the wire
    /// entirely (`skip_serializing_if`), so existing event shapes are
    /// byte-identical after the additive `data` field.
    #[test]
    fn crud_envelope_omits_data_on_the_wire() {
        let env = envelope(EventKind::Created, "pid-1", "Housing benefit appeal", None);
        assert!(env.data.is_none());
        let value = serde_json::to_value(&env).expect("serialize");
        assert!(
            !value.as_object().unwrap().contains_key("data"),
            "data must be absent for CRUD events"
        );
    }

    /// A `linked` envelope carries structured `data` (the edge detail),
    /// serializes it, and round-trips — while its `EventView` projection
    /// still exposes exactly the four frozen keys (edge detail is not
    /// leaked to the operator stream).
    #[test]
    fn linked_envelope_carries_data_but_projection_stays_frozen() {
        let data = serde_json::json!({ "edge_id": "e1", "edge_kind": "subject_of" });
        let env = envelope_with_data(
            EventKind::Linked,
            "case-pid",
            "Housing benefit appeal",
            Some("user-1"),
            data.clone(),
        );
        let value = serde_json::to_value(&env).expect("serialize");
        assert_eq!(value["kind"], "linked");
        assert_eq!(value["data"]["edge_kind"], "subject_of");
        let back: Envelope = serde_json::from_value(value).expect("round-trip");
        assert_eq!(back.data, Some(data));

        // The operator projection is unchanged: exactly {kind,name,pid,seq}.
        let view = serde_json::to_value(EventView::from(&env)).expect("view");
        let mut keys: Vec<&str> = view
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["kind", "name", "pid", "seq"]);
    }

    /// Pins the in-memory publisher: published envelopes read back newest
    /// last, projected to `EventView`, with strictly increasing `seq`.
    #[test]
    fn in_memory_publisher_publish_and_read_back() {
        let publisher = InMemoryPublisher::new();
        publisher.publish(envelope(
            EventKind::Created,
            "pid-1",
            "Housing benefit appeal",
            None,
        ));
        publisher.publish(envelope(
            EventKind::Updated,
            "pid-1",
            "Housing benefit appeal (rev 2)",
            None,
        ));
        let events = publisher.recent(10);
        assert!(events.len() >= 2);
        let last = events.last().unwrap();
        assert_eq!(last.kind, EventKind::Updated);
        assert_eq!(last.name, "Housing benefit appeal (rev 2)");
        // Sequence numbers are monotonic.
        assert!(events.windows(2).all(|w| w[0].seq < w[1].seq));
    }

    /// The transport selector parses `outbox` (case-insensitively, with
    /// surrounding whitespace), and falls back to `memory` for `memory`,
    /// the empty string, and any unrecognised value (fail-safe to today's
    /// behaviour). The `is_outbox` helper agrees.
    #[test]
    fn transport_parse_defaults_to_memory() {
        assert_eq!(EventTransport::parse("outbox"), EventTransport::Outbox);
        assert_eq!(EventTransport::parse("  OutBox "), EventTransport::Outbox);
        assert_eq!(EventTransport::parse("memory"), EventTransport::Memory);
        assert_eq!(EventTransport::parse(""), EventTransport::Memory);
        assert_eq!(EventTransport::parse("junk"), EventTransport::Memory);
        assert!(EventTransport::parse("outbox").is_outbox());
        assert!(!EventTransport::parse("memory").is_outbox());
    }

    /// Pins actor capture on the envelope: `Some(actor)` when supplied,
    /// `None` otherwise.
    #[test]
    fn actor_is_recorded_or_none() {
        let with = envelope(
            EventKind::Created,
            "pid-1",
            "Housing benefit appeal",
            Some("user-42"),
        );
        assert_eq!(with.actor.as_deref(), Some("user-42"));
        let without = envelope(EventKind::Created, "pid-1", "Housing benefit appeal", None);
        assert_eq!(without.actor, None);
    }

    /// Pins the process-wide free functions (`publish_with_actor` /
    /// `publish` / `recent`): events for a pid come back in monotonic
    /// `seq` order via the global publisher.
    #[test]
    fn process_publish_is_monotonic_and_projects() {
        publish_with_actor(EventKind::Created, "proc-pid", "Initial", Some("user-3"));
        publish(EventKind::Updated, "proc-pid", "Revised");
        let events = recent(100);
        let mine: Vec<&EventView> = events.iter().filter(|e| e.pid == "proc-pid").collect();
        assert!(mine.len() >= 2);
        assert!(mine.windows(2).all(|w| w[0].seq < w[1].seq));
    }
}
