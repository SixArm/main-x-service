//! Event stream — Phases 1 & 2 of the durable event bus.
//!
//! Every CRUD action publishes a canonical [`Envelope`](crate::streaming::Envelope). Two transports
//! sit behind the [`EventTransport`](crate::streaming::EventTransport) selector (config
//! `ORGANIZATION_EVENT_TRANSPORT`, default `memory`; see
//! `agents/share/event-bus.md` §7):
//!
//! - **`memory`** (Phase 1, default) — a process-wide ring buffer via the
//!   [`EventPublisher`](crate::streaming::EventPublisher) seam / [`InMemoryPublisher`](crate::streaming::InMemoryPublisher). Behaviour is
//!   identical to the original free-function ring buffer; no DB, no tx.
//! - **`outbox`** (Phase 2) — the [`OutboxPublisher`](crate::streaming::OutboxPublisher) inserts one
//!   `event_outbox` row **on the handler's transaction**, so the entity
//!   write and its event commit or roll back together (no committed
//!   change without its event, and vice versa). The transaction-aware
//!   write+emit path is exposed as [`create_and_emit`](crate::streaming::create_and_emit) /
//!   [`update_and_emit`](crate::streaming::update_and_emit) / [`delete_and_emit`](crate::streaming::delete_and_emit) / [`merge_and_emit`](crate::streaming::merge_and_emit), which
//!   both the native and FHIR controllers call so neither has to know the
//!   transport. Phase 3 (the Fluvio relay worker) is roadmap.
//!
//! The operator endpoint `GET /api/organizations/events/recent` returns
//! the flat [`EventView`](crate::streaming::EventView) projection (`{kind, pid, name, seq}`), a frozen
//! wire shape consumed by the front-end — served from the ring buffer
//! (`memory`) or the outbox (`outbox`) via [`recent_events`](crate::streaming::recent_events), identically.
//!
//! In axa there is no per-request shared state for this, so the
//! ring-buffer publisher is a `OnceLock`-initialised global.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use axa::postgres_sqlx::Db;
use organization_matcher::Organization;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::models::audit_logs::Model as AuditModel;
use crate::models::event_outbox::{Model as OutboxRow, OutboxInsert};
use crate::models::organizations::Model as OrgModel;
use crate::models::{ModelError, ModelResult};

/// The entity this service publishes events for.
pub const ENTITY: &str = "organization";

/// Current envelope schema version. Bumped on any breaking envelope
/// change; additive fields do not bump it (see event-bus.md §4).
pub const SCHEMA_VERSION: u32 = 1;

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
}

/// The canonical, versioned event envelope (event-bus.md §4).
///
/// One shape for every entity and every transport. Phase 1 omits
/// `occurred_at` and `data`: those are added at the outbox stage
/// (Phase 2), where the handler transaction supplies an authoritative
/// timestamp and the full record snapshot. No timestamp is included here
/// because Phase 1 keeps the in-memory envelope minimal — the wall-clock
/// `occurred_at` belongs with the durable outbox row, not the ring buffer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    /// Idempotency / dedup key, end to end (UUID v4).
    pub event_id: Uuid,
    /// Envelope schema version (see [`SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// The entity name (`snake_case`), e.g. `"organization"`.
    ///
    /// Serialized verbatim; on deserialize it is fixed to [`ENTITY`]
    /// (a `&'static str` cannot borrow from the input), which is correct
    /// because this service only ever emits its own entity.
    #[serde(skip_deserializing, default = "default_entity")]
    pub entity: &'static str,
    /// The kind of change.
    pub kind: EventKind,
    /// The record's public id.
    pub pid: String,
    /// Monotonic sequence number (per process).
    pub seq: u64,
    /// The user `pid` (bearer `sub`) that caused the change, when known.
    pub actor: Option<String>,
    /// The record's denormalised label (its name) at event time.
    pub name: String,
    /// For a `Merged` event, the absorbed duplicate's pid; `None`
    /// otherwise. The link-graph aggregator's merge-repointing consumer
    /// keys on this to move edges from the duplicate onto the survivor
    /// (`agents/share/cross-service-linking.md` §5.3). Additive — does
    /// not bump [`SCHEMA_VERSION`]; absent on deserialize (an older
    /// stored envelope, or a non-merge kind) defaults to `None`.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub merged_from: Option<String>,
}

/// The fixed entity name, used as the deserialize default for
/// [`Envelope::entity`] (a `&'static str` cannot borrow from input).
fn default_entity() -> &'static str {
    ENTITY
}

/// The flat operator-endpoint projection of an [`Envelope`].
///
/// This is the **frozen** `/events/recent` wire shape (`{kind, pid,
/// name, seq}`); the front-end consumes it. Do not add or rename fields.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EventView {
    /// The kind of change.
    pub kind: EventKind,
    /// The record's public id.
    pub pid: String,
    /// The record's name at the time of the event.
    pub name: String,
    /// Monotonic sequence number (per process).
    pub seq: u64,
}

/// Project a full [`Envelope`] down to the frozen [`EventView`] wire
/// shape, dropping the internal envelope fields the front-end never sees.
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

/// The publisher seam (event-bus.md §5). In Phase 1 the only
/// implementation is [`InMemoryPublisher`]; the outbox / Fluvio
/// implementations arrive in Phases 2–3.
pub trait EventPublisher: Send + Sync {
    /// Enqueue an event onto the stream. Never fails; an in-memory
    /// implementation that cannot push (e.g. a poisoned lock) drops the
    /// event silently — the audit log is the durable record.
    fn publish(&self, env: Envelope);

    /// The most recent events (newest last), projected to [`EventView`]
    /// and capped at `limit`.
    fn recent(&self, limit: usize) -> Vec<EventView>;
}

/// Ring-buffer capacity: the most recent `CAPACITY` events are retained;
/// older ones are evicted from the front. Bounds memory for an in-process
/// buffer that is not meant to be a durable log (the audit table is).
const CAPACITY: usize = 1000;

/// The in-memory ring-buffer publisher: today's behaviour, behind the
/// [`EventPublisher`] trait. Default for tests and single-node dev;
/// keeps `cargo test` DB-free.
#[derive(Debug, Default)]
pub struct InMemoryPublisher {
    /// The bounded FIFO of recent envelopes, `Mutex`-guarded for the
    /// cross-thread (multi-request) publish/read access.
    buffer: Mutex<VecDeque<Envelope>>,
}

impl InMemoryPublisher {
    /// Create an empty publisher with the configured capacity.
    #[must_use]
    pub fn new() -> Self {
        Self {
            buffer: Mutex::new(VecDeque::with_capacity(CAPACITY)),
        }
    }
}

impl EventPublisher for InMemoryPublisher {
    fn publish(&self, env: Envelope) {
        // A poisoned lock drops the event (the trait contract: never
        // fail); the audit log remains the durable record.
        if let Ok(mut buf) = self.buffer.lock() {
            // Enforce the cap by evicting the oldest before pushing.
            if buf.len() == CAPACITY {
                buf.pop_front();
            }
            buf.push_back(env);
        }
    }

    fn recent(&self, limit: usize) -> Vec<EventView> {
        // A poisoned lock yields an empty result rather than panicking.
        self.buffer.lock().map_or_else(
            |_| Vec::new(),
            |buf| {
                // Take the newest `limit` (iterate from the back), then
                // re-reverse so the result is oldest-to-newest.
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

/// The process-wide publisher instance, lazily initialised on first use.
/// In axa there is no per-request shared state for this, so a global is
/// the natural home (see the module docs).
fn publisher() -> &'static InMemoryPublisher {
    static PUBLISHER: OnceLock<InMemoryPublisher> = OnceLock::new();
    PUBLISHER.get_or_init(InMemoryPublisher::new)
}

/// Hand out the next monotonic per-process sequence number (starting at
/// 1). `Relaxed` is sufficient: `seq` only needs to be unique and
/// increasing, not synchronised with other memory.
fn next_seq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Build a fresh [`Envelope`] with a new `event_id` and the next `seq`.
fn envelope(kind: EventKind, pid: &str, name: &str, actor: Option<&str>) -> Envelope {
    Envelope {
        event_id: Uuid::new_v4(),
        schema_version: SCHEMA_VERSION,
        entity: ENTITY,
        kind,
        pid: pid.to_string(),
        seq: next_seq(),
        actor: actor.map(ToString::to_string),
        name: name.to_string(),
        merged_from: None,
    }
}

/// Build a fresh [`EventKind::Merged`] envelope for the surviving `pid`,
/// carrying the absorbed `merged_from` duplicate's pid. Identical to
/// [`envelope(EventKind::Merged, …)`](envelope) but with `merged_from`
/// populated, so the link-graph aggregator's merge-repointing consumer
/// can move edges off the duplicate onto the survivor.
fn merge_envelope(pid: &str, name: &str, actor: Option<&str>, merged_from: &Uuid) -> Envelope {
    Envelope {
        merged_from: Some(merged_from.to_string()),
        ..envelope(EventKind::Merged, pid, name, actor)
    }
}

/// Publish an event to the in-memory stream (no known actor).
///
/// Back-compat shim over [`publish_with_actor`]; never fails.
pub fn publish(kind: EventKind, pid: &str, name: &str) {
    publish_with_actor(kind, pid, name, None);
}

/// Publish an event, stamping the caller identity when known.
///
/// `actor` is the verified bearer `sub` (user `pid`) from
/// `MaybeAuthUser`, or `None` when no token was presented.
pub fn publish_with_actor(kind: EventKind, pid: &str, name: &str, actor: Option<&str>) {
    publisher().publish(envelope(kind, pid, name, actor));
}

/// The most recent events (newest last), projected to [`EventView`] and
/// capped at `limit`. Drives the frozen `/events/recent` endpoint for the
/// `memory` transport.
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
    /// Parse the `ORGANIZATION_EVENT_TRANSPORT` value. `outbox` selects the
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

/// The process-wide transport, read once from `ORGANIZATION_EVENT_TRANSPORT`
/// and cached (mirrors the auth `REQUIRE_AUTH` env pattern). Unset or
/// unrecognised ⇒ [`EventTransport::Memory`].
#[must_use]
pub fn transport() -> EventTransport {
    static TRANSPORT: OnceLock<EventTransport> = OnceLock::new();
    *TRANSPORT.get_or_init(|| {
        std::env::var("ORGANIZATION_EVENT_TRANSPORT")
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
/// already committed, and failing the request would tell the caller their
/// create did not happen when it did. A failure is logged at `ERROR`
/// (not `WARN`) because the consequence — a live record invisible to
/// search — is silent until someone notices a missing hit; the repair is
/// `cargo run -- task search_reindex`.
async fn index_best_effort(pid: Uuid, org: &Organization) {
    let Some(engine) = crate::search::engine() else {
        return;
    };
    let org = org.clone();
    if let Err(err) = off_runtime(move || engine.index_organization(pid, &org)).await {
        crate::metrics::Metrics::global()
            .organization_search_index_failures_total
            .inc();
        tracing::error!(%pid, error = %err, "failed to index organization; search will miss it until reindex");
    }
}

/// Remove a record from the full-text index, best-effort (same posture
/// as [`index_best_effort`]). Called on soft-delete and on the duplicate
/// side of a merge, so a retired record stops being a search hit.
async fn deindex_best_effort(pid: Uuid) {
    let Some(engine) = crate::search::engine() else {
        return;
    };
    if let Err(err) = off_runtime(move || engine.delete_organization(pid)).await {
        crate::metrics::Metrics::global()
            .organization_search_index_failures_total
            .inc();
        tracing::error!(%pid, error = %err, "failed to remove organization from index; search may still return it");
    }
}

/// What a write made on a caller's transaction still owes once that
/// transaction commits: under `memory`, the event and the best-effort
/// audit row; under both transports, the search index. Returned by
/// [`create_on`] and [`update_on`].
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
    /// The written row's name, the envelope's label.
    name: String,
    /// The written row's payload, the audit snapshot.
    snapshot: serde_json::Value,
    /// The acting user, if any.
    actor: Option<String>,
    /// The organization as written, for the search index.
    org: Organization,
}

impl AfterCommit {
    /// Run the side effects. Call only after the transaction the write
    /// was made on has committed; dropping it on a rollback is correct.
    pub async fn run(self, db: &PgPool) {
        if !transport().is_outbox() {
            let actor = self.actor.as_deref();
            publish_with_actor(self.kind, &self.pid.to_string(), &self.name, actor);
            audit_best_effort(db, self.pid, self.action, actor, Some(self.snapshot)).await;
        }
        index_best_effort(self.pid, &self.org).await;
    }
}

/// Insert an organization on the caller's open transaction `conn`, with
/// its `Created` outbox and audit rows on the same transaction under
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
    org: &Organization,
    actor: Option<&str>,
) -> ModelResult<(OrgModel, AfterCommit)> {
    let model = OrgModel::create(&mut *conn, org).await?;
    if transport().is_outbox() {
        let env = envelope(
            EventKind::Created,
            &model.pid.to_string(),
            &model.name,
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
        name: model.name.clone(),
        snapshot: model.data.clone(),
        actor: actor.map(str::to_string),
        org: org.clone(),
    };
    Ok((model, after))
}

/// Replace an organization's payload on the caller's open transaction
/// `conn`, with its `Updated` outbox and audit rows on the same
/// transaction under `outbox` (see [`create_on`]). Consumes the fetched
/// `model`.
///
/// # Errors
///
/// When the update, or (for `outbox`) the outbox or audit insert, fails.
pub async fn update_on(
    conn: &mut PgConnection,
    model: OrgModel,
    org: &Organization,
    actor: Option<&str>,
) -> ModelResult<(OrgModel, AfterCommit)> {
    let updated = model.update_data(&mut *conn, org).await?;
    if transport().is_outbox() {
        let env = envelope(
            EventKind::Updated,
            &updated.pid.to_string(),
            &updated.name,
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
        name: updated.name.clone(),
        snapshot: updated.data.clone(),
        actor: actor.map(str::to_string),
        org: org.clone(),
    };
    Ok((updated, after))
}

/// Create an organization and emit its `Created` event, atomically under
/// the active transport: [`create_on`] on a transaction of its own, then
/// the [`AfterCommit`] side effects. `memory`: the row commits, then the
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
    org: &Organization,
    actor: Option<&str>,
) -> ModelResult<OrgModel> {
    let mut txn = db.begin().await?;
    let (model, after) = create_on(&mut txn, org, actor).await?;
    txn.commit().await?;
    after.run(db).await;
    Ok(model)
}

/// Replace an organization's payload and emit its `Updated` event,
/// atomically under the active transport (see [`create_and_emit`] for the
/// two paths). Consumes the fetched `model`.
///
/// # Errors
///
/// When the update (or, for `outbox`, the outbox / audit insert) fails.
pub async fn update_and_emit(
    db: &PgPool,
    model: OrgModel,
    org: &Organization,
    actor: Option<&str>,
) -> ModelResult<OrgModel> {
    let mut txn = db.begin().await?;
    let (updated, after) = update_on(&mut txn, model, org, actor).await?;
    txn.commit().await?;
    after.run(db).await;
    Ok(updated)
}

/// Soft-delete an organization and emit its `Deleted` event, atomically
/// under the active transport. Returns the record's `(pid, name)` — captured
/// before the delete — so the caller can audit and respond.
///
/// # Errors
///
/// When the soft-delete (or, for `outbox`, the transaction / outbox
/// insert) fails.
pub async fn delete_and_emit(
    db: &PgPool,
    model: OrgModel,
    actor: Option<&str>,
) -> ModelResult<(Uuid, String)> {
    let (pid, name) = (model.pid, model.name.clone());
    match transport() {
        EventTransport::Memory => {
            model.soft_delete(db).await?;
            publish_with_actor(EventKind::Deleted, &pid.to_string(), &name, actor);
            audit_best_effort(db, pid, "deleted", actor, None).await;
        }
        EventTransport::Outbox => {
            let mut txn = db.begin().await?;
            model.soft_delete(&mut *txn).await?;
            let env = envelope(EventKind::Deleted, &pid.to_string(), &name, actor);
            OutboxPublisher.publish(&mut *txn, &env).await?;
            AuditModel::record(&mut *txn, pid, "deleted", actor, None).await?;
            txn.commit().await?;
        }
    }
    // A soft-deleted row is invisible to lookups, so it must stop being a
    // search hit too.
    deindex_best_effort(pid).await;
    Ok((pid, name))
}

/// Fold a duplicate into a survivor and emit the pair of events (`Merged`
/// on the survivor, `Deleted` on the duplicate), atomically under the
/// active transport. Both writes share one transaction under either
/// transport; under `outbox` the outbox and audit rows join it, and under
/// `memory` the in-memory events and best-effort audit rows follow the
/// commit. Returns `(merged_survivor, duplicate_pid, duplicate_name)` for
/// the caller's merge-record follow-up.
///
/// SEC-B5: `main` and `duplicate` were read, unlocked, by the handler
/// before this runs, so a second merge or a delete could retire either in
/// between. The transaction first locks both rows `FOR UPDATE`, in pid
/// order so two opposing merges cannot deadlock, then re-checks that both
/// are still active. A merge that lost the race fails closed and writes
/// nothing.
///
/// # Errors
///
/// [`ModelError::EntityNotFound`] when either row is no longer active
/// once locked; otherwise when either write (or, for `outbox`, the
/// outbox / audit inserts) fails. The transaction rolls back the whole
/// merge on any error.
pub async fn merge_and_emit(
    db: &PgPool,
    main: OrgModel,
    duplicate: OrgModel,
    merged_org: &Organization,
    actor: Option<&str>,
) -> ModelResult<(OrgModel, Uuid, String)> {
    let (dup_pid, dup_name) = (duplicate.pid, duplicate.name.clone());
    let main_pid = main.pid;
    let outbox = transport().is_outbox();
    let mut txn = db.begin().await?;
    let mut lock_pids = [main_pid, dup_pid];
    lock_pids.sort();
    for pid in lock_pids {
        OrgModel::lock_for_update(&mut txn, pid).await?;
    }
    if !OrgModel::is_active(&mut txn, main_pid).await?
        || !OrgModel::is_active(&mut txn, dup_pid).await?
    {
        txn.rollback().await?;
        return Err(ModelError::EntityNotFound);
    }
    let merged = main.update_data(&mut *txn, merged_org).await?;
    duplicate.soft_delete(&mut *txn).await?;
    if outbox {
        let merged_env = merge_envelope(&merged.pid.to_string(), &merged.name, actor, &dup_pid);
        OutboxPublisher.publish(&mut *txn, &merged_env).await?;
        let deleted_env = envelope(EventKind::Deleted, &dup_pid.to_string(), &dup_name, actor);
        OutboxPublisher.publish(&mut *txn, &deleted_env).await?;
        // Both audit rows join the same transaction as the merge.
        AuditModel::record(
            &mut *txn,
            merged.pid,
            "merged",
            actor,
            Some(merged.data.clone()),
        )
        .await?;
        AuditModel::record(&mut *txn, dup_pid, "merged_into", actor, None).await?;
    }
    txn.commit().await?;
    if !outbox {
        publisher().publish(merge_envelope(
            &merged.pid.to_string(),
            &merged.name,
            actor,
            &dup_pid,
        ));
        publish_with_actor(EventKind::Deleted, &dup_pid.to_string(), &dup_name, actor);
        audit_best_effort(db, merged.pid, "merged", actor, Some(merged.data.clone())).await;
        audit_best_effort(db, dup_pid, "merged_into", actor, None).await;
    }
    // The survivor absorbed the duplicate's names/identifiers, so it is
    // re-indexed with the merged payload; the duplicate is soft-deleted
    // and leaves the index. Doing only one of the two would let a merged
    // pair keep matching as two records.
    index_best_effort(merged.pid, merged_org).await;
    deindex_best_effort(dup_pid).await;
    Ok((merged, dup_pid, dup_name))
}

/// DB-free pins for the event stream: global round-trip + monotonic
/// `seq`, isolated-publisher behaviour, envelope serde, optional actor,
/// and the frozen `/events/recent` projection shape.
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

        let record = Organization::new("Held");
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

    /// The global publish/recent path round-trips through the ring
    /// buffer (retargeted from the original `publish_and_read_back`),
    /// and `seq` is monotonic.
    #[test]
    fn publish_and_read_back() {
        publish(EventKind::Created, "pid-1", "Acme");
        publish(EventKind::Updated, "pid-1", "Acme Inc");
        let events = recent(10);
        assert!(events.len() >= 2);
        let last = events.last().unwrap();
        assert_eq!(last.kind, EventKind::Updated);
        assert_eq!(last.name, "Acme Inc");
        // Sequence numbers are monotonic.
        assert!(events.windows(2).all(|w| w[0].seq < w[1].seq));
    }

    /// An isolated `InMemoryPublisher` round-trips an envelope to its
    /// `EventView` projection.
    #[test]
    fn in_memory_publisher_publish_then_recent() {
        let pub_ = InMemoryPublisher::new();
        pub_.publish(envelope(
            EventKind::Created,
            "pid-A",
            "Acme",
            Some("user-1"),
        ));
        pub_.publish(envelope(EventKind::Deleted, "pid-A", "Acme", None));
        let views = pub_.recent(10);
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].kind, EventKind::Created);
        assert_eq!(views[0].pid, "pid-A");
        assert_eq!(views[1].kind, EventKind::Deleted);
        assert!(views[0].seq < views[1].seq);
    }

    /// The envelope serializes and deserializes losslessly, carrying
    /// `schema_version == 1`.
    #[test]
    fn envelope_serde_round_trip() {
        let env = envelope(EventKind::Updated, "pid-X", "Acme Inc", Some("user-9"));
        let json = serde_json::to_value(&env).unwrap();
        assert_eq!(json["schema_version"], 1);
        assert_eq!(json["entity"], "organization");
        assert_eq!(json["kind"], "updated");
        assert_eq!(json["actor"], "user-9");
        let back: Envelope = serde_json::from_value(json).unwrap();
        assert_eq!(back.schema_version, SCHEMA_VERSION);
        assert_eq!(back.event_id, env.event_id);
        assert_eq!(back.seq, env.seq);
        assert_eq!(back.actor.as_deref(), Some("user-9"));
    }

    /// spec §13 (umbrella T-13): an ordinary (non-merge) envelope carries
    /// no `merged_from`, and is not serialized on the wire at all
    /// (additive field, omitted rather than `null` — matches
    /// `#[serde(skip_serializing_if = "Option::is_none")]`).
    #[test]
    fn ordinary_envelope_has_no_merged_from() {
        let env = envelope(EventKind::Created, "pid-1", "Acme", None);
        assert_eq!(env.merged_from, None);
        let json = serde_json::to_value(&env).unwrap();
        assert!(
            !json.as_object().unwrap().contains_key("merged_from"),
            "merged_from must be omitted, not null, when absent: {json}"
        );
    }

    /// spec §13 (umbrella T-13): `merge_envelope` builds a `Merged`
    /// envelope carrying the absorbed duplicate's pid in `merged_from` —
    /// the field the link-graph aggregator's merge-repointing consumer
    /// (`agents/share/cross-service-linking.md` §5.3) needs to move edges
    /// from the duplicate onto the survivor. It round-trips through JSON.
    #[test]
    fn merge_envelope_matches_the_link_graph_fixture() {
        let dup = Uuid::from_u128(0x4444_4444_4444_4444_8444_4444_4444_4444);
        let survivor = "11111111-1111-4111-8111-111111111111";
        assert_fixture(
            "organization-merged",
            &merge_envelope(survivor, "Example", None, &dup),
        );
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

    #[test]
    fn merge_envelope_carries_merged_from() {
        let dup_pid = Uuid::new_v4();
        let env = merge_envelope("survivor-pid", "Acme Inc", Some("user-1"), &dup_pid);
        assert_eq!(env.kind, EventKind::Merged);
        assert_eq!(env.pid, "survivor-pid");
        assert_eq!(env.merged_from, Some(dup_pid.to_string()));

        let json = serde_json::to_value(&env).unwrap();
        assert_eq!(json["merged_from"], dup_pid.to_string());
        let back: Envelope = serde_json::from_value(json).unwrap();
        assert_eq!(back.merged_from, Some(dup_pid.to_string()));
    }

    /// `actor` is `None` on the back-compat path and populated otherwise.
    #[test]
    fn actor_is_optional() {
        let with = envelope(EventKind::Created, "pid-1", "Acme", Some("user-7"));
        assert_eq!(with.actor.as_deref(), Some("user-7"));
        let without = envelope(EventKind::Created, "pid-1", "Acme", None);
        assert_eq!(without.actor, None);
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

    /// The `EventView` projection serializes to EXACTLY the frozen
    /// `/events/recent` shape: keys are `kind, pid, name, seq` and
    /// nothing else (front-end contract).
    #[test]
    fn event_view_projection_is_frozen_shape() {
        let env = envelope(EventKind::Created, "pid-1", "Acme", Some("user-1"));
        let view = EventView::from(&env);
        let json = serde_json::to_value(&view).unwrap();
        let obj = json.as_object().unwrap();
        let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["kind", "name", "pid", "seq"]);
        assert_eq!(obj["kind"], "created");
        assert_eq!(obj["pid"], "pid-1");
        assert_eq!(obj["name"], "Acme");
        assert!(obj["seq"].is_u64());
    }
}
