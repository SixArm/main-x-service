//! Event stream — Phases 1 & 2 of the durable event bus.
//!
//! Every CRUD action publishes a canonical [`Envelope`]. Two transports
//! sit behind the [`EventTransport`] selector (config
//! `CARE_PATHWAY_EVENT_TRANSPORT`, default `memory`; see
//! [`agents/share/event-bus.md`](../../../../agents/share/event-bus.md) §7):
//!
//! - **`memory`** (Phase 1, default) — a process-wide ring buffer via the
//!   [`EventPublisher`] seam / [`InMemoryPublisher`]. Behaviour is
//!   identical to the original free-function ring buffer; no DB, no tx.
//! - **`outbox`** (Phase 2) — the [`OutboxPublisher`] inserts one
//!   `event_outbox` row **on the handler's transaction**, so the entity
//!   write and its event commit or roll back together (no committed
//!   change without its event, and vice versa). The transaction-aware
//!   write+emit path is exposed as [`create_and_emit`] /
//!   [`update_and_emit`] / [`delete_and_emit`] / [`merge_and_emit`], which
//!   both the native and FHIR controllers call so neither has to know the
//!   transport. Phase 3 (the Fluvio relay worker) is roadmap.
//!
//! `occurred_at` and `data` are omitted from the in-memory [`Envelope`]:
//! the design (§4) places them at the outbox stage, where the handler
//! transaction supplies an authoritative timestamp.
//!
//! The operator endpoint `GET /api/care-pathways/events/recent` returns
//! the flat [`EventView`] projection (`{kind, pid, name, seq}`), a frozen
//! wire shape consumed by the front-end — served from the ring buffer
//! (`memory`) or the outbox (`outbox`) via [`recent_events`], identically.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use axa::postgres_sqlx::Db;
use care_pathway_matcher::CarePathway;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::models::ModelResult;
use crate::models::audit_logs::Model as AuditModel;
use crate::models::care_pathways::Model as PathwayModel;
use crate::models::entity_links::{Model as EntityLinkModel, NewEdge};
use crate::models::event_outbox::{Model as OutboxRow, OutboxInsert};
use crate::models::merge_records::Model as MergeRecordModel;

/// Current envelope schema version. Bumped only on a breaking change to
/// the [`Envelope`] shape; additive fields do not bump it.
pub const SCHEMA_VERSION: u32 = 1;

/// The `snake_case` entity name carried by every envelope from this service.
pub const ENTITY: &str = "care_pathway";

/// Deserialize default for [`Envelope::entity`]: a `&'static str` cannot
/// borrow from the input, so on deserialize the field is fixed to
/// [`ENTITY`] (correct — this service only ever emits its own entity).
/// Without this the derived `Deserialize` would only hold for `'static`,
/// breaking the owned `serde_json::from_value` used to project outbox rows.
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
    /// A cross-service outbound edge was asserted
    /// (`agents/share/cross-service-linking.md` §4.2).
    Linked,
    /// A cross-service outbound edge was withdrawn.
    Unlinked,
}

/// The canonical, versioned event envelope (design §4).
///
/// One shape for every entity and transport. Phase 1 omits `occurred_at`
/// and `data`; those arrive at the outbox stage (Phase 2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    /// Idempotency / dedup key for consumers (UUID v4).
    pub event_id: Uuid,
    /// Envelope schema version (currently [`SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// The `snake_case` entity name, e.g. `"care_pathway"`.
    ///
    /// Serialized verbatim; on deserialize it is fixed to [`ENTITY`] (a
    /// `&'static str` cannot borrow from the input), which is correct
    /// because this service only ever emits its own entity.
    #[serde(skip_deserializing, default = "default_entity")]
    pub entity: &'static str,
    /// The kind of change.
    pub kind: EventKind,
    /// The care pathway's public id.
    pub pid: String,
    /// Monotonic sequence number (per process).
    pub seq: u64,
    /// The user pid from the bearer token, when known.
    pub actor: Option<String>,
    /// The care pathway's name at the time of the event.
    pub name: String,
    /// Kind-specific detail. Carries the §4.2 edge shape on
    /// `linked` / `unlinked`, and is absent on everything else.
    ///
    /// **Additive**: `skip_serializing_if` keeps the CRUD envelopes
    /// byte-identical to what they were before link events existed, so
    /// nothing downstream that parses them has to change. `default`
    /// keeps older stored outbox payloads deserializable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    /// On `merged`, the pid of the record merged into `pid`. The link-graph
    /// aggregator refuses a `merged` event without it, and uses it to move
    /// that record's edges. Omitted from every other event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_from: Option<String>,
}

/// Operator-facing projection of an [`Envelope`] (design §4).
///
/// Serializes to the **frozen** `/events/recent` wire shape — exactly the
/// keys `kind`, `pid`, `name`, `seq`, byte-identical to the previous
/// `PathwayEvent`. The front-end recent-activity view depends on this.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EventView {
    /// The kind of change.
    pub kind: EventKind,
    /// The care pathway's public id.
    pub pid: String,
    /// The care pathway's name at the time of the event.
    pub name: String,
    /// Monotonic sequence number (per process).
    pub seq: u64,
}

impl From<&Envelope> for EventView {
    /// Project an [`Envelope`] down to the frozen operator wire shape,
    /// dropping the internal fields (`event_id`, `schema_version`,
    /// `entity`, `actor`) that the `/events/recent` view never exposes.
    fn from(env: &Envelope) -> Self {
        Self {
            kind: env.kind,
            pid: env.pid.clone(),
            name: env.name.clone(),
            seq: env.seq,
        }
    }
}

/// The publisher seam (design §5).
///
/// In Phase 1 the only implementation is [`InMemoryPublisher`]; Phase 2
/// adds `OutboxPublisher` (in-transaction `event_outbox` insert) behind
/// the same trait. The publish path never silently drops on the durable
/// implementation.
pub trait EventPublisher: Send + Sync {
    /// Publish an event to the stream.
    fn publish(&self, env: Envelope);
    /// Recent events for the operator endpoint, newest last, capped at
    /// `limit` (projection of §4).
    fn recent(&self, limit: usize) -> Vec<EventView>;
}

/// Ring-buffer capacity: the most recent 1000 events are retained;
/// publishing past this evicts the oldest. Bounds memory on a long-lived
/// process while keeping enough history for the operator view.
const CAPACITY: usize = 1000;

/// Today's ring buffer behind the [`EventPublisher`] seam. Default for
/// tests and single-node dev; keeps `cargo test` DB-free.
#[derive(Debug, Default)]
pub struct InMemoryPublisher {
    buffer: Mutex<VecDeque<Envelope>>,
}

impl InMemoryPublisher {
    /// Construct an empty in-memory publisher.
    #[must_use]
    pub fn new() -> Self {
        Self {
            buffer: Mutex::new(VecDeque::with_capacity(CAPACITY)),
        }
    }

    /// Replace the name on every buffered event about one of `pids`.
    fn rename(&self, pids: &[Uuid], name: &str) {
        let pids: Vec<String> = pids.iter().map(Uuid::to_string).collect();
        // A poisoned lock already makes `recent` answer nothing.
        if let Ok(mut buf) = self.buffer.lock() {
            for env in buf.iter_mut().filter(|env| pids.contains(&env.pid)) {
                env.name = name.to_string();
            }
        }
    }
}

impl EventPublisher for InMemoryPublisher {
    /// Push to the ring buffer. Never fails; if the lock is poisoned the
    /// event is dropped (the audit log is the durable record).
    fn publish(&self, env: Envelope) {
        if let Ok(mut buf) = self.buffer.lock() {
            if buf.len() == CAPACITY {
                buf.pop_front();
            }
            buf.push_back(env);
        }
    }

    /// Return the newest `limit` events in chronological order. Takes the
    /// last `limit` from the back of the buffer, then re-reverses so the
    /// result is oldest-to-newest. A poisoned lock yields an empty vec.
    fn recent(&self, limit: usize) -> Vec<EventView> {
        self.buffer.lock().map_or_else(
            |_| Vec::new(),
            |buf| buf.iter().rev().take(limit).rev().map(Into::into).collect(),
        )
    }
}

/// The process-wide publisher global, lazily initialised on first use.
fn publisher() -> &'static InMemoryPublisher {
    static PUBLISHER: OnceLock<InMemoryPublisher> = OnceLock::new();
    PUBLISHER.get_or_init(InMemoryPublisher::new)
}

/// Allocate the next per-process event sequence number (starts at 1).
/// `Relaxed` is sufficient: we only need monotonic uniqueness, not
/// ordering relative to other memory operations.
fn next_seq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Build a canonical [`Envelope`] for a change, allocating the next
/// per-process sequence number.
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

/// Build an envelope carrying kind-specific `data` — the §4.2 edge
/// detail for `linked` / `unlinked`.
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

/// Publish an event to the in-memory stream (actor unknown).
///
/// Back-compatible call surface; equivalent to
/// [`publish_with_actor`] with `actor == None`.
pub fn publish(kind: EventKind, pid: &str, name: &str) {
    publish_with_actor(kind, pid, name, None);
}

/// Publish an event to the in-memory stream, stamping the bearer-token
/// `actor` when the caller is known. Never fails.
pub fn publish_with_actor(kind: EventKind, pid: &str, name: &str, actor: Option<&str>) {
    publisher().publish(envelope(kind, pid, name, actor));
}

/// The most recent events (newest last), capped at `limit`. Returns the
/// frozen [`EventView`] projection consumed by `/events/recent`.
#[must_use]
pub fn recent(limit: usize) -> Vec<EventView> {
    publisher().recent(limit)
}

/// Take an erased care pathway's name out of the in-memory stream: every
/// buffered event about one of `pids` (the pathway and its enrolments,
/// whose events carry its name) shows `tombstone_name` instead. Call it
/// after the erasure commits. The buffer is this process's own; another
/// replica's is not reached, and holds nothing across a restart.
pub fn rename_recent(pids: &[Uuid], tombstone_name: &str) {
    publisher().rename(pids, tombstone_name);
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
    /// Parse the `CARE_PATHWAY_EVENT_TRANSPORT` value. `outbox` selects the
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

/// The process-wide transport, read once from `CARE_PATHWAY_EVENT_TRANSPORT`
/// and cached (mirrors the auth `REQUIRE_AUTH` env pattern). Unset or
/// unrecognised ⇒ [`EventTransport::Memory`].
#[must_use]
pub fn transport() -> EventTransport {
    static TRANSPORT: OnceLock<EventTransport> = OnceLock::new();
    *TRANSPORT.get_or_init(|| {
        std::env::var("CARE_PATHWAY_EVENT_TRANSPORT")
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
    /// Insert one `event_outbox` row for `env` **on `conn`**. Pass the
    /// open transaction (`&mut *txn`) to share the entity mutation's commit
    /// boundary. `occurred_at` is stamped now (the Phase-1 envelope has no
    /// wall-clock time).
    ///
    /// # Errors
    ///
    /// When the envelope pid is not a UUID, or the insert fails.
    pub async fn publish(self, conn: impl Into<Db<'_>>, env: &Envelope) -> ModelResult<()> {
        let insert = OutboxInsert::from_envelope(env, chrono::Utc::now().into())?;
        insert.insert_on(conn).await?;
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
/// consequence — a live pathway invisible to search, and so invisible to
/// the duplicate detector that blocks on the index — is silent until
/// someone notices a missing hit. The repair is
/// `cargo run -- task search_reindex`.
async fn index_best_effort(pid: Uuid, pathway: &CarePathway) {
    let Some(engine) = crate::search::engine() else {
        return;
    };
    let pathway = pathway.clone();
    if let Err(err) = off_runtime(move || engine.index_pathway(pid, &pathway)).await {
        crate::metrics::Metrics::global()
            .care_pathway_search_index_failures_total
            .inc();
        tracing::error!(%pid, error = %err, "failed to index care pathway; search will miss it until reindex");
    }
}

/// Remove a record from the full-text index, best-effort (same posture
/// as `index_best_effort`). Called on soft-delete and on the duplicate
/// side of a merge, so a retired pathway stops being a search hit, and
/// after a GDPR erasure commits, so the erased content leaves the index.
pub async fn deindex_best_effort(pid: Uuid) {
    let Some(engine) = crate::search::engine() else {
        return;
    };
    if let Err(err) = off_runtime(move || engine.delete_pathway(pid)).await {
        crate::metrics::Metrics::global()
            .care_pathway_search_index_failures_total
            .inc();
        tracing::error!(%pid, error = %err, "failed to remove care pathway from index");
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
    /// The pathway as written, for the search index.
    pathway: CarePathway,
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
        index_best_effort(self.pid, &self.pathway).await;
    }
}

/// Insert a care pathway on the caller's open transaction `conn`, with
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
    pathway: &CarePathway,
    actor: Option<&str>,
) -> ModelResult<(PathwayModel, AfterCommit)> {
    let model = PathwayModel::create(&mut *conn, pathway).await?;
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
        pathway: pathway.clone(),
    };
    Ok((model, after))
}

/// Replace a care pathway's payload on the caller's open transaction
/// `conn`, with its `Updated` outbox and audit rows on the same
/// transaction under `outbox` (see [`create_on`]). Consumes the fetched
/// `model`.
///
/// # Errors
///
/// When the update, or (for `outbox`) the outbox or audit insert, fails.
pub async fn update_on(
    conn: &mut PgConnection,
    model: PathwayModel,
    pathway: &CarePathway,
    actor: Option<&str>,
) -> ModelResult<(PathwayModel, AfterCommit)> {
    let updated = model.update_data(&mut *conn, pathway).await?;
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
        pathway: pathway.clone(),
    };
    Ok((updated, after))
}

/// Create a care pathway and emit its `Created` event, atomically under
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
    pathway: &CarePathway,
    actor: Option<&str>,
) -> ModelResult<PathwayModel> {
    let mut txn = db.begin().await?;
    let (model, after) = create_on(&mut txn, pathway, actor).await?;
    txn.commit().await?;
    after.run(db).await;
    Ok(model)
}

/// Replace a care pathway's payload and emit its `Updated` event,
/// atomically under the active transport (see [`create_and_emit`] for the
/// two paths). `txn` holds the lock on `model`'s row
/// ([`PathwayModel::lock`]), so what the caller decided about that row
/// still holds; this commits it.
///
/// # Errors
///
/// When the update (or, for `outbox`, the outbox / audit insert) fails.
pub async fn update_and_emit(
    db: &PgPool,
    mut txn: Transaction<'static, Postgres>,
    model: PathwayModel,
    pathway: &CarePathway,
    actor: Option<&str>,
) -> ModelResult<PathwayModel> {
    let (updated, after) = update_on(&mut txn, model, pathway, actor).await?;
    txn.commit().await?;
    after.run(db).await;
    Ok(updated)
}

/// Soft-delete a care pathway and emit its `Deleted` event, atomically
/// under the active transport. `txn` holds the lock on `model`'s row
/// ([`PathwayModel::lock`]); this commits it.
///
/// # Errors
///
/// When the soft-delete (or, for `outbox`, the outbox / audit insert)
/// fails; nothing is written then, and no event is published.
pub async fn delete_and_emit(
    db: &PgPool,
    mut txn: Transaction<'static, Postgres>,
    model: PathwayModel,
    actor: Option<&str>,
) -> ModelResult<()> {
    let (pid, name) = (model.pid, model.name.clone());
    let outbox = transport().is_outbox();
    model.soft_delete(&mut *txn).await?;
    if outbox {
        let env = envelope(EventKind::Deleted, &pid.to_string(), &name, actor);
        OutboxPublisher.publish(&mut *txn, &env).await?;
        AuditModel::record(&mut *txn, pid, "deleted", actor, None).await?;
    }
    txn.commit().await?;
    if !outbox {
        publish_with_actor(EventKind::Deleted, &pid.to_string(), &name, actor);
        audit_best_effort(db, pid, "deleted", actor, None).await;
    }
    // A soft-deleted row is invisible to lookups, so it must stop being a
    // search hit too.
    deindex_best_effort(pid).await;
    Ok(())
}

/// The canonical §4.2 edge detail — **the same shape the `linked` /
/// `unlinked` events carry**, so the link-graph aggregator deserializes
/// it directly for reconciliation (§8). `from_ref` is this service's
/// `care_pathway_instance:<pid>` URN: a journey belongs to an enrolment,
/// not to the pathway template.
fn edge_data(link: &EntityLinkModel) -> serde_json::Value {
    serde_json::json!({
        "edge_id": link.id.to_string(),
        "from_ref": format!("care_pathway_instance:{}", link.from_pid),
        "to_ref": link.to_ref,
        "edge_kind": link.kind,
        "role": link.role,
        "confidence": link.confidence,
        "provenance": link.provenance,
        "valid_from": link.valid_from.map(|d| d.to_string()),
        "valid_to": link.valid_to.map(|d| d.to_string()),
    })
}

/// The `unlinked` detail: enough for the aggregator to find and remove
/// the edge without re-deriving it.
fn unlink_data(link: &EntityLinkModel) -> serde_json::Value {
    serde_json::json!({
        "edge_id": link.id.to_string(),
        "from_ref": format!("care_pathway_instance:{}", link.from_pid),
        "to_ref": link.to_ref,
        "edge_kind": link.kind,
    })
}

/// Assert a cross-service outbound edge and emit its `linked` event,
/// atomically under the active transport.
///
/// Under `outbox` the edge row, the outbox row and the audit row share
/// **one** transaction: a committed edge without its event would leave
/// the aggregator permanently unaware of a link that exists, and nothing
/// downstream could tell. `name` is the pathway template's name, carried
/// on the envelope for the operator event view.
///
/// # Errors
///
/// When the upsert (or, under `outbox`, the transaction / outbox /
/// audit insert) fails.
pub async fn link_and_emit(
    db: &PgPool,
    edge: &NewEdge,
    name: &str,
    actor: Option<&str>,
) -> ModelResult<EntityLinkModel> {
    let from_pid = edge.from_pid;
    let from_pid_str = from_pid.to_string();
    match transport() {
        EventTransport::Memory => {
            let link = EntityLinkModel::upsert(db, edge).await?;
            let data = edge_data(&link);
            publisher().publish(envelope_with_data(
                EventKind::Linked,
                &from_pid_str,
                name,
                actor,
                data.clone(),
            ));
            audit_best_effort(db, from_pid, "linked", actor, Some(data)).await;
            Ok(link)
        }
        EventTransport::Outbox => {
            let mut txn = db.begin().await?;
            let link = EntityLinkModel::upsert(&mut *txn, edge).await?;
            let data = edge_data(&link);
            let env =
                envelope_with_data(EventKind::Linked, &from_pid_str, name, actor, data.clone());
            OutboxPublisher.publish(&mut *txn, &env).await?;
            AuditModel::record(&mut *txn, from_pid, "linked", actor, Some(data)).await?;
            txn.commit().await?;
            Ok(link)
        }
    }
}

/// Withdraw a cross-service outbound edge and emit its `unlinked` event,
/// atomically under the active transport.
///
/// # Errors
///
/// When the soft-delete (or, under `outbox`, the transaction / outbox /
/// audit insert) fails.
pub async fn unlink_and_emit(
    db: &PgPool,
    link: EntityLinkModel,
    name: &str,
    actor: Option<&str>,
) -> ModelResult<()> {
    let from_pid = link.from_pid;
    let from_pid_str = from_pid.to_string();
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

/// Fold a duplicate into a survivor and emit the pair of events (`Merged`
/// on the survivor, `Deleted` on the duplicate), atomically under the
/// active transport. Both row writes and the merge-history row share
/// `txn` under either transport; under `outbox` the outbox and audit rows
/// join it, and under `memory` the in-memory events and best-effort audit
/// rows follow the commit. Returns the survivor as merged.
///
/// `txn` holds the locks on both rows and `main` and `duplicate` were read
/// under them ([`PathwayModel::lock_pair`]), so the fold uses what is stored
/// now: a payload read earlier would undo an edit that committed since, and
/// a merge or delete that retired either row has already been refused.
///
/// # Errors
///
/// When a stored payload does not parse, or any write fails. The
/// transaction rolls back the whole merge.
pub async fn merge_and_emit(
    db: &PgPool,
    mut txn: Transaction<'static, Postgres>,
    main: PathwayModel,
    duplicate: PathwayModel,
    reason: Option<&str>,
    actor: Option<&str>,
) -> ModelResult<PathwayModel> {
    let (dup_pid, dup_name) = (duplicate.pid, duplicate.name.clone());
    let outbox = transport().is_outbox();
    let folded = crate::merge::merge_pathways(&main.to_pathway()?, &duplicate.to_pathway()?);
    let merged = main.update_data(&mut *txn, &folded.merged).await?;
    duplicate.soft_delete(&mut *txn).await?;
    MergeRecordModel::record(
        &mut *txn,
        merged.pid,
        dup_pid,
        reason,
        actor,
        Some(folded.transferred),
    )
    .await?;
    if outbox {
        let merged_env = merge_envelope(&merged.pid.to_string(), &merged.name, actor, dup_pid);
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
            dup_pid,
        ));
        publish_with_actor(EventKind::Deleted, &dup_pid.to_string(), &dup_name, actor);
        audit_best_effort(db, merged.pid, "merged", actor, Some(merged.data.clone())).await;
        audit_best_effort(db, dup_pid, "merged_into", actor, None).await;
    }
    // The survivor absorbed the duplicate's names/identifiers, so it is
    // re-indexed with the merged payload; the duplicate is soft-deleted
    // and leaves the index. Doing only one of the two would let a merged
    // pair keep matching as two records.
    index_best_effort(merged.pid, &folded.merged).await;
    deindex_best_effort(dup_pid).await;
    Ok(merged)
}

/// Tests for the Phase-1 in-memory event path: publish/read-back,
/// monotonic sequencing, the envelope's Serde round-trip, and the frozen
/// `EventView` wire shape. All DB-free.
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

        let record = CarePathway::new("Held");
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
            kind: "continues_as".to_string(),
            to_ref: "patient_flow_stay:22222222-2222-4222-8222-222222222222".to_string(),
            role: None,
            confidence: Some(1.0),
            provenance: "operator".to_string(),
            valid_from: chrono::NaiveDate::from_ymd_opt(2026, 1, 1),
            valid_to: None,
            deleted_at: None,
        };
        let pid = link.from_pid.to_string();
        let linked = envelope_with_data(EventKind::Linked, &pid, "Example", None, edge_data(&link));
        assert_fixture("care-pathway-linked", &linked);
        let unlinked = envelope_with_data(
            EventKind::Unlinked,
            &pid,
            "Example",
            None,
            unlink_data(&link),
        );
        assert_fixture("care-pathway-unlinked", &unlinked);
        let dup = Uuid::from_u128(0x4444_4444_4444_4444_8444_4444_4444_4444);
        assert_fixture(
            "care-pathway-merged",
            &merge_envelope(&pid, "Example", None, dup),
        );
    }

    /// The `InMemoryPublisher` round-trips a published envelope to its
    /// projection (retargets the previous `publish_and_read_back`).
    #[test]
    fn publish_and_read_back() {
        publish(EventKind::Created, "pid-1", "Acute Stroke Care Pathway");
        publish(EventKind::Updated, "pid-1", "Acute Stroke Pathway");
        let events = recent(10);
        assert!(events.len() >= 2);
        let last = events.last().unwrap();
        assert_eq!(last.kind, EventKind::Updated);
        assert_eq!(last.name, "Acute Stroke Pathway");
        // Sequence numbers are monotonic.
        assert!(events.windows(2).all(|w| w[0].seq < w[1].seq));
    }

    /// A fresh `InMemoryPublisher` (not the global) publishes and reads
    /// back its own buffer, independent of process-wide state.
    #[test]
    fn in_memory_publisher_is_self_contained() {
        let pub_ = InMemoryPublisher::new();
        assert!(pub_.recent(10).is_empty());
        pub_.publish(envelope(EventKind::Created, "p", "Name", None));
        let got = pub_.recent(10);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].pid, "p");
        assert_eq!(got[0].name, "Name");
    }

    /// The envelope round-trips through Serde and carries `schema_version` 1.
    ///
    /// `entity` is `&'static str`, so deserialization borrows from a
    /// `'static` JSON buffer (the in-memory transport never deserializes
    /// envelopes; this only guards the wire shape).
    #[test]
    fn envelope_serde_round_trip() {
        let env = envelope(EventKind::Merged, "pid-x", "Stroke", Some("user-7"));
        let json: &'static str = Box::leak(serde_json::to_string(&env).unwrap().into_boxed_str());
        let back: Envelope = serde_json::from_str(json).unwrap();
        assert_eq!(back.schema_version, SCHEMA_VERSION);
        assert_eq!(back.schema_version, 1);
        assert_eq!(back.entity, ENTITY);
        assert_eq!(back.kind, EventKind::Merged);
        assert_eq!(back.pid, "pid-x");
        assert_eq!(back.name, "Stroke");
        assert_eq!(back.actor.as_deref(), Some("user-7"));
        assert_eq!(back.event_id, env.event_id);
    }

    /// The `EventView` projection serializes to EXACTLY the frozen
    /// `/events/recent` keys: `kind`, `pid`, `name`, `seq` — and nothing
    /// else. The front-end recent-activity view depends on this shape.
    #[test]
    fn event_view_has_exactly_the_frozen_keys() {
        let env = envelope(EventKind::Created, "pid-1", "Acute Stroke", Some("user-1"));
        let view = EventView::from(&env);
        let value = serde_json::to_value(&view).unwrap();
        let obj = value.as_object().unwrap();
        let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["kind", "name", "pid", "seq"]);
        // Frozen lowercase kind rendering.
        assert_eq!(obj["kind"], serde_json::json!("created"));
        assert_eq!(obj["pid"], serde_json::json!("pid-1"));
        assert_eq!(obj["name"], serde_json::json!("Acute Stroke"));
        // The actor is intentionally NOT projected to the operator view.
        assert!(!obj.contains_key("actor"));
    }

    /// `actor` is populated when supplied and `None` via the bare
    /// `publish` surface.
    #[test]
    fn actor_is_populated_or_none() {
        let with = envelope(EventKind::Updated, "p", "n", Some("user-9"));
        assert_eq!(with.actor.as_deref(), Some("user-9"));
        let without = envelope(EventKind::Updated, "p", "n", None);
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

    /// Sequence numbers are monotonic across publishes on one publisher.
    #[test]
    fn seq_is_monotonic() {
        let pub_ = InMemoryPublisher::new();
        for i in 0..5 {
            pub_.publish(envelope(EventKind::Created, &format!("p{i}"), "n", None));
        }
        let events = pub_.recent(10);
        assert_eq!(events.len(), 5);
        assert!(events.windows(2).all(|w| w[0].seq < w[1].seq));
    }
}
