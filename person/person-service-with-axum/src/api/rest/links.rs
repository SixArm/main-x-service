//! Cross-service entity-link endpoints — the **write side** of
//! `agents/share/cross-service-linking.md` (§4.1, §4.2) for the person
//! service.
//!
//! Person is the reference originator of the `same_identity`
//! (person ↔ worker) backbone edge (§9) — the federation link that
//! resolves one human across the general (person) and workforce (worker)
//! registries and powers the aggregator's `single-view`. These endpoints
//! record an **outbound** edge in this service's own `entity_links` table
//! (persistence in [`crate::db::entity_links`]). The write is
//! **optimistic**: it stores the assertion and never calls the target
//! (worker) service — verification is the read-model aggregator's job.
//!
//! Authorization reuses the person record-level ABAC guard
//! ([`authorize_record`](crate::api::rest::auth::authorize_record)): a link write/read/delete is gated at the same
//! level as writing/reading the underlying person (a no-op when
//! `PERSON_REQUIRE_AUTH` is off). Each mutation writes a best-effort
//! audit row.
//!
//! **Cross-service `linked`/`unlinked` events are emitted** (LNK-1): the
//! durable [`Envelope`](crate::streaming::Envelope) gained
//! [`EventKind::Linked`](crate::streaming::EventKind)/`Unlinked` + an
//! additive `data` field carrying the §4.2 edge detail, so under the
//! `outbox` transport the edge upsert and its `linked` (or `unlinked`)
//! event commit in one transaction (the outbox guarantee); under `memory`
//! the in-memory [`PersonEvent::Linked`](crate::streaming::PersonEvent) is
//! published as a lossy dev signal (it carries only the two `Uuid`s). The
//! **bulk endpoint** ([`bulk_links`](crate::api::rest::links::bulk_links)) remains the aggregator's sync
//! reconciliation path (design §8).

use crate::api::{ApiProblem, ok};
use axa::client::ClientAddr;
use axa::extract::{Json, Path, Query};
use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity_ref::{EdgeKind, EntityRef, EntityType};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use authentication_verifier::Action;

use time::OffsetDateTime;

use super::auth::{MaybeAuthUser, audit_context_of, authorize_record, person_resource_attrs};
use super::state::AppState;
use crate::db::AuditContext;
use crate::db::entity_links::{self, NewEdge};
use crate::db::models::entity_links::Model as EntityLinkModel;
use crate::db::outbox::OutboxInsert;
use crate::db::repositories::lock_live;
use crate::models::Person;
use crate::streaming::{Envelope, EventKind, EventTransport, PersonEvent, transport};

/// Body of `POST /api/persons/{id}/links`: the edge to assert from this
/// person. `to_ref` is the far record's `EntityRef` URN (a `worker:<uuid>`
/// for `same_identity`, an `organization:<uuid>` for `works_at` /
/// `member_of`); `kind` is an edge-kind token (§9). `provenance` defaults
/// to `operator`.
#[derive(Debug, Deserialize)]
pub struct LinkRequest {
    /// The edge kind token (§9); person originates `same_identity`,
    /// `works_at`, or `member_of` (see `validate_edge`).
    pub kind: String,
    /// The far record's `EntityRef` URN, e.g. `worker:<uuid>`.
    pub to_ref: String,
    /// Optional role label — unused by person's edge kinds (`role` is an
    /// `employed_by` field, which is worker-originated); person's
    /// `works_at` / `member_of` affiliations carry only the temporal window.
    #[serde(default)]
    pub role: Option<String>,
    /// Optional confidence in `[0.0, 1.0]` (defaults to unset).
    #[serde(default)]
    pub confidence: Option<f64>,
    /// Optional provenance override; defaults to `operator`.
    #[serde(default)]
    pub provenance: Option<String>,
    /// Optional validity start (`YYYY-MM-DD`).
    #[serde(default)]
    pub valid_from: Option<chrono::NaiveDate>,
    /// Optional validity end (`YYYY-MM-DD`).
    #[serde(default)]
    pub valid_to: Option<chrono::NaiveDate>,
    /// Optional per-component score breakdown (T-32). Only meaningful
    /// together with `kind = "same_identity"` and
    /// `provenance = "matcher_suggested"`: the link-graph aggregator's
    /// cross-service comparator (`link_graph_service::suggest::IdentityMatchScore`)
    /// sends its breakdown here, and [`create_link`] maps it verbatim
    /// into the review-queue row's `score_breakdown` column so an
    /// operator sees *why* the pair was suggested. Ignored (never
    /// persisted anywhere) for any other `kind`/`provenance` combination.
    #[serde(default)]
    pub score_breakdown: Option<serde_json::Value>,
}

/// A stored edge as returned to the operator: a clean projection of the
/// `entity_links` row. `from_ref` is reconstructed as this crate's
/// `person:<id>` URN. Distinct from the aggregator-facing [`EdgeDetail`]
/// (`edge_id` / `edge_kind` field names). `Deserialize` is derived for
/// the integration-test/front-end-client side of the wire, not because
/// this crate ever reads one back in.
#[derive(Debug, Serialize, Deserialize)]
pub struct LinkView {
    /// The edge id (also the event's `edge_id`).
    pub id: String,
    /// This person as an `EntityRef` URN (`person:<id>`).
    pub from_ref: String,
    /// The edge kind token.
    pub kind: String,
    /// The far record's `EntityRef` URN.
    pub to_ref: String,
    /// Optional role label.
    pub role: Option<String>,
    /// Optional confidence.
    pub confidence: Option<f64>,
    /// Provenance.
    pub provenance: String,
    /// Optional validity start (`YYYY-MM-DD`).
    pub valid_from: Option<String>,
    /// Optional validity end (`YYYY-MM-DD`).
    pub valid_to: Option<String>,
}

impl LinkView {
    /// Project a stored [`EntityLinkModel`] to its operator response view.
    fn of(m: &EntityLinkModel) -> Self {
        Self {
            id: m.id.to_string(),
            from_ref: format!("person:{}", m.from_pid),
            kind: m.kind.clone(),
            to_ref: m.to_ref.clone(),
            role: m.role.clone(),
            confidence: m.confidence,
            provenance: m.provenance.clone(),
            valid_from: date_str(m.valid_from),
            valid_to: date_str(m.valid_to),
        }
    }
}

/// The canonical §4.2 edge detail — **the shape the aggregator's
/// reconciliation pull consumes** (`edge_id` / `edge_kind` field names,
/// `from_ref` as `person:<id>`), so the link-graph aggregator
/// deserializes it directly into its `LinkedEvent`. Distinct from the
/// operator-facing [`LinkView`] (`id` / `kind`).
#[derive(Debug, Serialize)]
pub struct EdgeDetail {
    /// The edge id.
    pub edge_id: String,
    /// This person as an `EntityRef` URN (`person:<id>`).
    pub from_ref: String,
    /// The far record's `EntityRef` URN.
    pub to_ref: String,
    /// The edge kind token.
    pub edge_kind: String,
    /// Optional role label.
    pub role: Option<String>,
    /// Optional confidence.
    pub confidence: Option<f64>,
    /// Provenance.
    pub provenance: String,
    /// Optional validity start (`YYYY-MM-DD`).
    pub valid_from: Option<String>,
    /// Optional validity end (`YYYY-MM-DD`).
    pub valid_to: Option<String>,
}

impl EdgeDetail {
    /// Project a stored [`EntityLinkModel`] to its canonical §4.2 shape.
    fn of(m: &EntityLinkModel) -> Self {
        Self {
            edge_id: m.id.to_string(),
            from_ref: format!("person:{}", m.from_pid),
            to_ref: m.to_ref.clone(),
            edge_kind: m.kind.clone(),
            role: m.role.clone(),
            confidence: m.confidence,
            provenance: m.provenance.clone(),
            valid_from: date_str(m.valid_from),
            valid_to: date_str(m.valid_to),
        }
    }
}

/// Format a stored `time::Date` as a `YYYY-MM-DD` string (via the domain
/// `chrono::NaiveDate`, whose `Display` is ISO-8601).
fn date_str(d: Option<time::Date>) -> Option<String> {
    d.map(|d| crate::db::convert::time_to_date(d).to_string())
}

/// Query params for the bulk-links endpoint.
#[derive(Debug, Deserialize)]
pub struct BulkParams {
    /// Optional RFC3339 lower bound on `created_at` for an incremental
    /// pull; absent ⇒ a full replay.
    #[serde(default)]
    pub since: Option<String>,
}

/// The edge kinds person may **originate** (§9 registry): the
/// `same_identity` backbone (person → worker) and — LNK-3 — the
/// `works_at` / `member_of` affiliations (person → organization).
/// `employed_by` is worker-originated, `subject_of` is case-originated, so
/// they are not in this set.
const PERMITTED_KINDS: [EdgeKind; 3] = [
    EdgeKind::SameIdentity,
    EdgeKind::WorksAt,
    EdgeKind::MemberOf,
];

/// Validate an incoming edge: `to_ref` must parse as an [`EntityRef`],
/// `kind` must be a known [`EdgeKind`] that person may originate
/// (`PERMITTED_KINDS` — `same_identity` person → worker, `works_at` /
/// `member_of` person → organization), and its endpoint pair must be
/// permitted by the §9 registry ([`EdgeKind::permits`]). Rejects (with a
/// message the handler surfaces as `422`): a kind person does not originate
/// (e.g. `employed_by`, `subject_of`), an edge pointing at the wrong target
/// type, an unknown kind, and a malformed `to_ref`. Pure and DB-free, so the
/// accept/reject matrix is unit-tested without a database.
///
/// # Errors
///
/// Returns a human-readable reason when the ref is malformed, the kind is
/// unknown, the kind is not one person originates, or the endpoint pair is
/// not permitted for the kind.
pub fn validate_edge(kind: &str, to_ref: &str) -> Result<(EdgeKind, EntityRef), String> {
    let to = to_ref
        .parse::<EntityRef>()
        .map_err(|e| format!("invalid to_ref: {e}"))?;
    let edge_kind =
        EdgeKind::from_token(kind).ok_or_else(|| format!("unknown edge kind: {kind:?}"))?;
    if !PERMITTED_KINDS.contains(&edge_kind) {
        return Err(format!(
            "person does not originate `{edge_kind}` edges (allowed: same_identity, works_at, member_of)"
        ));
    }
    if !edge_kind.permits(EntityType::Person, to.entity_type) {
        return Err(format!(
            "edge kind `{edge_kind}` does not permit person → {} \
             (same_identity → worker, works_at/member_of → organization)",
            to.entity_type
        ));
    }
    Ok((edge_kind, to))
}

/// `404` — unknown person id, as an RFC 9457 problem like every other
/// person REST error.
fn not_found(id: Uuid) -> Response {
    ApiProblem::new("not_found", format!("Person with id '{id}' not found"))
        .respond(StatusCode::NOT_FOUND)
        .into_response()
}

/// `404` for an edge that is unknown, already withdrawn or another person's.
fn link_not_found(link_id: Uuid) -> Response {
    ApiProblem::new("not_found", format!("link '{link_id}' not found"))
        .respond(StatusCode::NOT_FOUND)
        .into_response()
}

/// `500` — database failure.
fn db_error(e: &crate::Error) -> Response {
    ApiProblem::new("database_error", format!("{e}"))
        .respond(StatusCode::INTERNAL_SERVER_ERROR)
        .into_response()
}

/// Map a record-level authorization rejection `(status, reason)` to a
/// JSON error response (`403` policy-denied / `401` fail-safe), matching
/// the rest of the crate's `"FORBIDDEN"` code convention regardless of
/// the actual status (see `api/rest/handlers.rs`).
fn rejection((status, reason): (StatusCode, String)) -> Response {
    ApiProblem::new("forbidden", reason)
        .respond(status)
        .into_response()
}

/// LNK-1: publish the in-memory `PersonEvent::Linked` / `Unlinked` dev
/// signal for `link` on the `memory` transport. This is **lossy** — the
/// in-memory enum carries only two `Uuid`s, not the edge kind or the
/// target's entity type — so it exists for the `/events/recent` dev view;
/// the link-graph aggregator consumes the durable (`outbox`) path, which
/// carries the full §4.2 edge detail in the envelope `data`.
fn publish_in_memory(state: &AppState, link: &EntityLinkModel, kind: EventKind) {
    let Ok(to) = link.to_ref.parse::<EntityRef>() else {
        return;
    };
    let now = chrono::Utc::now();
    let event = match kind {
        EventKind::Linked => PersonEvent::Linked {
            person_id: link.from_pid,
            linked_id: to.id,
            timestamp: now,
        },
        EventKind::Unlinked => PersonEvent::Unlinked {
            person_id: link.from_pid,
            unlinked_id: to.id,
            timestamp: now,
        },
        _ => return,
    };
    if let Err(e) = state.event_publisher.publish(event) {
        tracing::warn!("failed to publish in-memory person link event: {e}");
    }
}

/// The `linked` / `unlinked` envelope for one edge (§4.2).
pub(crate) fn link_envelope(
    person: &Person,
    link: &EntityLinkModel,
    actor: Option<&str>,
    kind: EventKind,
) -> crate::Result<Envelope> {
    let data = serde_json::to_value(EdgeDetail::of(link))
        .map_err(|e| crate::Error::Streaming(format!("failed to serialize edge detail: {e}")))?;
    let env = Envelope::for_link(
        &link.from_pid.to_string(),
        &person.full_name(),
        actor,
        kind,
        data,
    );
    Ok(env)
}

/// LNK-1: durably enqueue a `Linked` / `Unlinked` envelope carrying the
/// §4.2 edge `data`, **on the given transaction** so the event commits
/// atomically with the edge mutation (the outbox guarantee). `kind` is
/// [`EventKind::Linked`] or [`EventKind::Unlinked`].
pub(crate) async fn enqueue_link_event(
    txn: &mut sqlx::PgConnection,
    person: &Person,
    link: &EntityLinkModel,
    actor: Option<&str>,
    kind: EventKind,
) -> crate::Result<()> {
    let env = link_envelope(person, link, actor, kind)?;
    OutboxInsert::from_envelope(&env, OffsetDateTime::now_utc())?
        .insert_on(txn)
        .await?;
    Ok(())
}

/// The JSON an audit row about an edge holds.
fn audit_values(edge: &impl Serialize) -> crate::Result<serde_json::Value> {
    serde_json::to_value(edge)
        .map_err(|e| crate::Error::internal(format!("failed to serialize edge: {e}")))
}

/// Upsert an outbound edge and emit its `linked` event on the active
/// transport (LNK-1). The edge, its audit row (when `audit` names the caller)
/// and, under `outbox`, the §4.2 `linked` envelope commit in one
/// transaction; under `memory` the in-memory dev signal
/// ([`publish_in_memory`]) follows the commit.
///
/// The transaction first locks the person's live row, so nothing is written
/// for a person erased or deleted since the caller read it: that is
/// [`crate::Error::PersonNotFound`].
async fn upsert_and_emit(
    state: &AppState,
    edge: &NewEdge,
    actor: Option<&str>,
    audit: Option<&AuditContext>,
) -> crate::Result<EntityLinkModel> {
    let transport = transport();
    let mut txn = state.db.begin().await?;
    let person = lock_live(&mut txn, edge.from_pid).await?;
    let link = entity_links::upsert(&mut *txn, edge).await?;
    if transport == EventTransport::Outbox {
        enqueue_link_event(&mut txn, &person, &link, actor, EventKind::Linked).await?;
    }
    if let Some(ctx) = audit {
        state
            .audit_log
            .log_create_on(
                &mut *txn,
                "person_link",
                link.id,
                audit_values(&LinkView::of(&link))?,
                ctx,
            )
            .await?;
    }
    txn.commit().await?;
    if transport == EventTransport::Memory {
        publish_in_memory(state, &link, EventKind::Linked);
    }
    Ok(link)
}

/// Soft-delete an outbound edge and emit its `unlinked` event on the active
/// transport (LNK-1), mirroring [`upsert_and_emit`]. An edge already
/// withdrawn is `None`, and nothing is written.
async fn soft_delete_and_emit(
    state: &AppState,
    row: &EntityLinkModel,
    actor: Option<&str>,
    audit: Option<&AuditContext>,
) -> crate::Result<Option<EntityLinkModel>> {
    let transport = transport();
    let mut txn = state.db.begin().await?;
    let person = lock_live(&mut txn, row.from_pid).await?;
    let Some(link) = entity_links::soft_delete(&mut *txn, row).await? else {
        return Ok(None);
    };
    if transport == EventTransport::Outbox {
        enqueue_link_event(&mut txn, &person, &link, actor, EventKind::Unlinked).await?;
    }
    if let Some(ctx) = audit {
        state
            .audit_log
            .log_delete_on(
                &mut *txn,
                "person_link",
                link.id,
                audit_values(&EdgeDetail::of(row))?,
                ctx,
            )
            .await?;
    }
    txn.commit().await?;
    if transport == EventTransport::Memory {
        publish_in_memory(state, &link, EventKind::Unlinked);
    }
    Ok(Some(link))
}

/// Create / upsert an outbound edge from a person.
/// `POST /api/persons/{id}/links`.
///
/// Loads the person (`404` if unknown), authorises at the person-write
/// level, validates the edge (`422` otherwise), idempotently upserts the
/// `entity_links` row with its audit row, emits its `linked` event (LNK-1;
/// durably under the `outbox` transport), and responds `200` with the stored
/// [`LinkView`].
pub async fn create_link(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
    client: ClientAddr,
    Json(req): Json<LinkRequest>,
) -> Response {
    let person = match state.person_repository.get_by_id(&id).await {
        Ok(Some(p)) => p,
        Ok(None) => return not_found(id),
        Err(e) => return db_error(&e),
    };
    if let Err(r) = authorize_record(&caller, Action::Write, &person_resource_attrs(&person)) {
        return rejection(r);
    }
    let (edge_kind, to) = match validate_edge(&req.kind, &req.to_ref) {
        Ok(pair) => pair,
        Err(reason) => {
            return ApiProblem::new("validation", reason)
                .respond(StatusCode::UNPROCESSABLE_ENTITY)
                .into_response();
        }
    };
    let provenance = req
        .provenance
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| "operator".to_string());
    let edge = NewEdge {
        from_pid: person.id,
        kind: edge_kind.as_str().to_string(),
        // Store the canonical URN form (normalised by `EntityRef`).
        to_ref: to.to_string(),
        role: req.role,
        confidence: req.confidence,
        provenance,
        valid_from: req.valid_from,
        valid_to: req.valid_to,
    };
    // LNK-1: upsert the edge and emit its `linked` event on the active
    // transport (durably + atomically under `outbox`; in-memory under
    // `memory`).
    let actor = caller.claims().map(|c| c.sub.as_str());
    let ctx = audit_context_of(&caller, client);
    let link = match upsert_and_emit(&state, &edge, actor, Some(&ctx)).await {
        Ok(row) => row,
        Err(crate::Error::PersonNotFound(_)) => return not_found(id),
        Err(e) => return db_error(&e),
    };
    // T-32 (OQ-9(b)): a suggested `same_identity` edge also surfaces in
    // the review queue, so an operator can confirm/reject it. Runs after
    // the edge write succeeds (no point queuing a review for an edge that
    // was never actually written) and is best-effort — see
    // `queue_cross_service_review`'s doc.
    if edge_kind == EdgeKind::SameIdentity && edge.provenance == "matcher_suggested" {
        queue_cross_service_review(
            &state,
            person.id,
            to.id,
            edge.confidence,
            req.score_breakdown,
        )
        .await;
    }
    ok(StatusCode::OK, LinkView::of(&link)).into_response()
}

/// T-32 (`agents/share/cross-service-linking.md` §5.2,
/// `link-graph-service-with-axum/spec/16-open-questions.md` OQ-9(b)):
/// when a `same_identity` edge is asserted with
/// `provenance = "matcher_suggested"`, also surface it in person's
/// existing deduplication review queue. There is no new
/// aggregator-hosted review surface — the suggestion job's `POST` to
/// this very handler **is** the write that puts the pair in front of an
/// operator; this function is what makes that true rather than merely
/// asserted.
///
/// `record_id_a` is always the person pid and `record_id_b` the worker
/// pid — see [`crate::db::review_queue::upsert_cross_service`]'s doc for
/// why this fixed convention matters and why it does not reuse
/// [`crate::db::review_queue::upsert`]'s order-normalizing insert (that
/// normalization is correct for within-entity dedup, where the two ids
/// are interchangeable, and actively wrong here, where they are not).
///
/// Best-effort: the edge itself is already durably written by the time
/// this runs, so a failure here (including a missing `confidence`, which
/// the `NOT NULL match_score` column requires) is logged, not surfaced
/// to the caller — the same posture [`create_link`]'s own audit write
/// already takes just below this call site.
async fn queue_cross_service_review(
    state: &AppState,
    person_id: Uuid,
    worker_id: Uuid,
    confidence: Option<f64>,
    score_breakdown: Option<serde_json::Value>,
) {
    let Some(match_score) = confidence else {
        tracing::warn!(
            %person_id,
            %worker_id,
            "matcher_suggested same_identity link with no confidence; \
             skipping the review-queue row (match_score is NOT NULL)"
        );
        return;
    };
    let item = crate::db::review_queue::NewReviewItem {
        record_id_a: person_id,
        record_id_b: worker_id,
        match_score,
        match_quality: crate::models::review_queue::match_quality_for_score(match_score)
            .to_string(),
        detection_method: "cross_service_same_identity".to_string(),
        score_breakdown,
        // The far record is a worker in another service; no pair to
        // compute evidence over here.
        evidence: None,
        status: "pending".to_string(),
        provenance: "matcher_suggested".to_string(),
    };
    if let Err(e) = crate::db::review_queue::upsert_cross_service(&state.db, &item).await {
        tracing::warn!(
            %person_id,
            %worker_id,
            "failed to queue cross-service same_identity review: {e}"
        );
    }
}

/// T-32 promotion: reassert a suggested `same_identity` edge as
/// `operator` / `1.0` confidence. "Promotion IS the existing person
/// link-write path" (OQ-9(b)) — this calls the very same
/// [`upsert_and_emit`] [`create_link`] uses, so the promoted edge keeps
/// its stable id (idempotent on `entity_links`'s own `(from_pid, kind,
/// to_ref, valid_from)` key — [`entity_links::upsert`]'s doc) and emits
/// the normal `linked` event under the active transport, exactly as an
/// operator asserting the edge directly would.
///
/// Called from `api::rest::handlers::review_decision`'s `confirmed`
/// branch. Returns `Ok(None)` when `person_id` no longer resolves to a
/// person (best-effort: the caller logs and moves on rather than failing
/// the whole review decision, which has already succeeded by the time
/// this runs).
///
/// # Errors
///
/// Returns the crate database/streaming error if the upsert or event
/// enqueue fails.
pub(crate) async fn promote_cross_service_link(
    state: &AppState,
    person_id: Uuid,
    worker_id: Uuid,
    actor: Option<&str>,
) -> crate::Result<Option<EntityLinkModel>> {
    let edge = NewEdge {
        from_pid: person_id,
        kind: EdgeKind::SameIdentity.as_str().to_string(),
        to_ref: EntityRef::new(EntityType::Worker, worker_id).to_string(),
        role: None,
        confidence: Some(1.0),
        provenance: "operator".to_string(),
        valid_from: None,
        valid_to: None,
    };
    match upsert_and_emit(state, &edge, actor, None).await {
        Ok(link) => Ok(Some(link)),
        Err(crate::Error::PersonNotFound(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// T-32 rejection: withdraw a suggested `same_identity` edge —
/// soft-delete + `unlinked` event via the same [`soft_delete_and_emit`]
/// path `DELETE /api/persons/{id}/links/{link_id}` uses. Unlike that
/// endpoint, there is no `link_id` to key on here (a review-queue row
/// carries only the person/worker pair), so the edge is located by its
/// natural key via [`entity_links::find_active_by_key`].
///
/// Called from `api::rest::handlers::review_decision`'s `rejected`
/// branch. Returns `Ok(None)` when there is nothing to withdraw (the
/// person no longer exists, or the edge was already withdrawn / never
/// actually written) — same best-effort posture as
/// [`promote_cross_service_link`].
///
/// # Errors
///
/// Returns the crate database/streaming error if the lookup, soft-delete,
/// or event enqueue fails.
pub(crate) async fn reject_cross_service_link(
    state: &AppState,
    person_id: Uuid,
    worker_id: Uuid,
    actor: Option<&str>,
) -> crate::Result<Option<EntityLinkModel>> {
    let to_ref = EntityRef::new(EntityType::Worker, worker_id).to_string();
    let Some(row) = entity_links::find_active_by_key(
        &state.db,
        person_id,
        EdgeKind::SameIdentity.as_str(),
        &to_ref,
    )
    .await?
    else {
        return Ok(None);
    };
    match soft_delete_and_emit(state, &row, actor, None).await {
        Err(crate::Error::PersonNotFound(_)) => Ok(None),
        withdrawn => withdrawn,
    }
}

/// List a person's active outbound edges. `GET /api/persons/{id}/links`.
///
/// Loads the person (`404` if unknown), authorises at the person-read
/// level, and responds `200` with the active [`LinkView`]s (newest
/// first).
pub async fn list_links(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    caller: MaybeAuthUser,
) -> Response {
    let person = match state.person_repository.get_by_id(&id).await {
        Ok(Some(p)) => p,
        Ok(None) => return not_found(id),
        Err(e) => return db_error(&e),
    };
    if let Err(r) = authorize_record(&caller, Action::Read, &person_resource_attrs(&person)) {
        return rejection(r);
    }
    match entity_links::list_active(&state.db, person.id).await {
        Ok(rows) => {
            let views: Vec<LinkView> = rows.iter().map(LinkView::of).collect();
            ok(StatusCode::OK, views).into_response()
        }
        Err(e) => db_error(&e),
    }
}

/// Withdraw (soft-delete) an outbound edge.
/// `DELETE /api/persons/{id}/links/{link_id}`.
///
/// Loads the person (`404` if unknown), authorises at the person-delete
/// level, finds the person-scoped active edge (`404` if
/// unknown/withdrawn/other person), soft-deletes it with its audit row,
/// emits its `unlinked` event (LNK-1; durably under the `outbox` transport),
/// and responds `200` with an empty JSON body.
pub async fn delete_link(
    State(state): State<AppState>,
    Path((id, link_id)): Path<(Uuid, Uuid)>,
    caller: MaybeAuthUser,
    client: ClientAddr,
) -> Response {
    let person = match state.person_repository.get_by_id(&id).await {
        Ok(Some(p)) => p,
        Ok(None) => return not_found(id),
        Err(e) => return db_error(&e),
    };
    if let Err(r) = authorize_record(&caller, Action::Delete, &person_resource_attrs(&person)) {
        return rejection(r);
    }
    let row = match entity_links::find_active(&state.db, person.id, link_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return link_not_found(link_id),
        Err(e) => return db_error(&e),
    };
    // LNK-1: soft-delete the edge and emit its `unlinked` event on the
    // active transport (durably + atomically under `outbox`).
    let actor = caller.claims().map(|c| c.sub.as_str());
    let ctx = audit_context_of(&caller, client);
    match soft_delete_and_emit(&state, &row, actor, Some(&ctx)).await {
        Ok(Some(_)) => ok(StatusCode::OK, json!({})).into_response(),
        Ok(None) => link_not_found(link_id),
        Err(crate::Error::PersonNotFound(_)) => not_found(id),
        Err(e) => db_error(&e),
    }
}

/// Authorise the cross-person **bulk** governed read (SEC-G1). Unlike the
/// per-`{id}` endpoints there is no single person to key on, so a dump of
/// **every** `same_identity` (person → worker) edge — identity-linking PII
/// — is treated as a privileged read: [`Action::Destructive`], which the
/// built-in default policy grants only to a machine peer (`svc=true`) or an
/// `admin` caller (a deployment can grant a dedicated reconcile identity).
/// A no-op when `PERSON_REQUIRE_AUTH` is off (family default-off posture).
fn authorize_bulk(caller: &MaybeAuthUser) -> std::result::Result<(), (StatusCode, String)> {
    let (action, resource) = governed_bulk_authz();
    authorize_record(caller, action, &resource).map(|_| ())
}

/// The action + resource attributes the governed bulk read authorizes
/// with. Pure, so the security-critical classification — that a bulk dump
/// is [`Action::Destructive`] (default-deny), **not** [`Action::Read`]
/// (default-allow) — is unit-tested without a policy/DB (SEC-G1).
fn governed_bulk_authz() -> (Action, BTreeMap<String, Vec<String>>) {
    (
        Action::Destructive,
        BTreeMap::from([("governed".to_string(), vec!["same_identity".to_string()])]),
    )
}

/// `GET /api/persons/links[?since=<rfc3339>]` — every active outbound
/// edge across all persons, in the canonical §4.2 shape, for the
/// link-graph aggregator's reconciliation (design §8).
///
/// Surfaces **all** `same_identity` (person → worker) edges at once, so it
/// is gated as a privileged governed read (`authorize_bulk`, SEC-G1): a
/// default read-only caller is refused (`403` when enforcement is on),
/// unlike the blanket guard's coarse read action. Every surfacing is
/// audited.
///
/// Returns `{ "edges": [EdgeDetail…] }`. `422` when `since` is not valid
/// RFC3339.
pub async fn bulk_links(
    State(state): State<AppState>,
    caller: MaybeAuthUser,
    client: ClientAddr,
    Query(params): Query<BulkParams>,
) -> Response {
    if let Err(r) = authorize_bulk(&caller) {
        return rejection(r);
    }
    let since = match params.since.as_deref() {
        None => None,
        // A caller's instant converts fallibly: RFC3339 admits years the
        // storage type cannot hold, and `since=2999-…` must be a `422`, not
        // a panic (security invariant 2).
        Some(s) => match chrono::DateTime::parse_from_rfc3339(s)
            .map_err(|e| e.to_string())
            .and_then(|dt| {
                crate::db::convert::try_ts_to_offset(dt.with_timezone(&chrono::Utc))
                    .ok_or_else(|| "out of range".to_string())
            }) {
            Ok(since) => Some(since),
            Err(e) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({ "error": format!("invalid `since` (want RFC3339): {e}") })),
                )
                    .into_response();
            }
        },
    };
    match entity_links::list_all_active(&state.db, since).await {
        Ok(rows) => {
            let edges: Vec<EdgeDetail> = rows.iter().map(EdgeDetail::of).collect();
            // Audit every bulk surfacing of same_identity edges. There is no
            // single person, so the entity id is nil (a system/bulk marker).
            if let Err(e) = state
                .audit_log
                .log_export(
                    "person_links_bulk",
                    Uuid::nil(),
                    json!({ "kind": "same_identity", "count": edges.len(), "since": params.since }),
                    &audit_context_of(&caller, client),
                )
                .await
            {
                tracing::warn!("failed to audit person bulk-links read: {e}");
            }
            (StatusCode::OK, Json(json!({ "edges": edges }))).into_response()
        }
        Err(e) => db_error(&e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut person = Person::new(
            crate::models::HumanName {
                use_type: None,
                family: "Example".to_string(),
                given: vec!["Fixture".to_string()],
                prefix: vec![],
                suffix: vec![],
            },
            crate::models::Gender::Unknown,
        );
        person.id = Uuid::from_u128(0x1111_1111_1111_4111_8111_1111_1111_1111);
        let link = EntityLinkModel {
            id: Uuid::from_u128(0x3333_3333_3333_4333_8333_3333_3333_3333),
            from_pid: person.id,
            kind: "same_identity".to_string(),
            to_ref: "worker:22222222-2222-4222-8222-222222222222".to_string(),
            role: None,
            confidence: Some(1.0),
            provenance: "operator".to_string(),
            valid_from: None,
            valid_to: None,
            created_at: time::OffsetDateTime::UNIX_EPOCH,
            deleted_at: None,
        };
        for (name, kind) in [
            ("person-linked", EventKind::Linked),
            ("person-unlinked", EventKind::Unlinked),
        ] {
            let env = link_envelope(&person, &link, None, kind).expect("envelope");
            assert_fixture(name, &env);
        }
        let dup = Uuid::from_u128(0x4444_4444_4444_4444_8444_4444_4444_4444);
        assert_fixture("person-merged", &Envelope::for_merge(&person, &dup));
    }

    const WORKER: &str = "worker:0c4f1e2a-0000-4000-8000-000000000000";
    const PERSON: &str = "person:0c4f1e2a-0000-4000-8000-000000000001";
    const ORG: &str = "organization:0c4f1e2a-0000-4000-8000-000000000002";

    /// The `same_identity` backbone: person → worker.
    #[test]
    fn accepts_same_identity_person_to_worker() {
        let (kind, to) =
            validate_edge("same_identity", WORKER).expect("same_identity person→worker");
        assert_eq!(kind, EdgeKind::SameIdentity);
        assert_eq!(to.entity_type, EntityType::Worker);
    }

    /// LNK-3: the `works_at` / `member_of` affiliations, person → organization.
    #[test]
    fn accepts_works_at_and_member_of_person_to_org() {
        let (kind, to) = validate_edge("works_at", ORG).expect("works_at person→org");
        assert_eq!(kind, EdgeKind::WorksAt);
        assert_eq!(to.entity_type, EntityType::Organization);

        let (kind, to) = validate_edge("member_of", ORG).expect("member_of person→org");
        assert_eq!(kind, EdgeKind::MemberOf);
        assert_eq!(to.entity_type, EntityType::Organization);
    }

    /// An affiliation requires an organization target — a worker / person
    /// target is rejected by the endpoint check.
    #[test]
    fn rejects_affiliation_to_non_org() {
        assert!(validate_edge("works_at", WORKER).is_err());
        assert!(validate_edge("member_of", PERSON).is_err());
    }

    /// SEC-G1: the governed bulk-links read must be classified as a
    /// privileged `Destructive` action (default-deny), NOT `Read`
    /// (default-allow). A downgrade here reopens the mass PII leak, so pin
    /// it. (The full 401/403/200 behaviour is proven e2e by the case
    /// service's `bulk_links_requires_elevated_authority`, which shares this
    /// `authorize_record(Destructive)` gate.)
    #[test]
    fn governed_bulk_read_is_classified_destructive() {
        let (action, resource) = governed_bulk_authz();
        assert_eq!(
            action,
            Action::Destructive,
            "must not be Read (default-allow)"
        );
        assert_eq!(resource["governed"], vec!["same_identity".to_string()]);
    }

    /// `subject_of` (case → person) is not a person-originated edge.
    #[test]
    fn rejects_subject_of() {
        assert!(validate_edge("subject_of", PERSON).is_err());
    }

    /// `same_identity` requires a worker target — a person (or any
    /// non-worker) target is rejected by the endpoint check.
    #[test]
    fn rejects_same_identity_to_non_worker() {
        assert!(validate_edge("same_identity", PERSON).is_err());
        assert!(validate_edge("same_identity", ORG).is_err());
    }

    /// Kinds person does not originate (worker-originated `employed_by`,
    /// case-originated `subject_of`) are rejected before the endpoint check.
    #[test]
    fn rejects_kinds_person_does_not_originate() {
        assert!(validate_edge("employed_by", ORG).is_err());
        assert!(validate_edge("subject_of", PERSON).is_err());
    }

    /// A malformed `to_ref` (not a valid `EntityRef` URN) is rejected.
    #[test]
    fn rejects_malformed_to_ref() {
        for bad in ["not-a-ref", "worker:", "widget:123", ""] {
            assert!(validate_edge("same_identity", bad).is_err(), "{bad:?}");
        }
    }

    /// An unknown edge-kind token is rejected before the endpoint check.
    #[test]
    fn rejects_unknown_kind() {
        assert!(validate_edge("befriends", WORKER).is_err());
    }

    /// DB-gated round-trip against a real Postgres (set `DB_URL`):
    /// upsert an edge → `list_all_active` projects the canonical
    /// `edge_id` / `edge_kind` / `from_ref = person:<id>` shape → the
    /// idempotent re-upsert keeps the same id → soft-delete removes it
    /// from the active set.
    #[tokio::test]
    #[ignore = "requires DB_URL to a migrated Postgres"]
    async fn round_trip_upsert_bulk_list_delete() {
        let url = std::env::var("DB_URL").expect("DB_URL");
        let db = sqlx::PgPool::connect(&url).await.expect("connect");
        let from_pid = Uuid::new_v4();
        let to_ref = format!("worker:{}", Uuid::new_v4());
        let (kind, to) = validate_edge("same_identity", &to_ref).expect("valid");
        let edge = NewEdge {
            from_pid,
            kind: kind.as_str().to_string(),
            to_ref: to.to_string(),
            role: None,
            confidence: Some(1.0),
            provenance: "operator".to_string(),
            valid_from: None,
            valid_to: None,
        };
        let created = entity_links::upsert(&db, &edge).await.expect("upsert");
        // Idempotent re-assert keeps the same edge id.
        let reasserted = entity_links::upsert(&db, &edge).await.expect("re-upsert");
        assert_eq!(created.id, reasserted.id, "upsert is idempotent on the key");

        let all = entity_links::list_all_active(&db, None)
            .await
            .expect("bulk");
        let mine = all
            .iter()
            .find(|m| m.id == created.id)
            .expect("edge present in bulk list");
        let detail = EdgeDetail::of(mine);
        assert_eq!(detail.edge_id, created.id.to_string());
        assert_eq!(detail.edge_kind, "same_identity");
        assert_eq!(detail.from_ref, format!("person:{from_pid}"));
        assert_eq!(detail.to_ref, to_ref);

        let found = entity_links::find_active(&db, from_pid, created.id)
            .await
            .expect("find")
            .expect("active");
        let withdrawn = entity_links::soft_delete(&db, &found)
            .await
            .expect("delete");
        assert!(withdrawn.is_some());
        let again = entity_links::soft_delete(&db, &found)
            .await
            .expect("repeat");
        assert!(again.is_none(), "an edge is withdrawn once");
        let after = entity_links::list_all_active(&db, None)
            .await
            .expect("bulk2");
        assert!(
            !after.iter().any(|m| m.id == created.id),
            "soft-deleted edge is gone from the active set"
        );
    }

    /// LNK-1 (DB-gated): the `outbox` emit path enqueues a `linked`
    /// `event_outbox` row **transactionally** with the edge upsert, carrying
    /// the §4.2 edge detail in the envelope payload's `data` — the shape the
    /// link-graph aggregator consumes off the bus.
    #[tokio::test]
    #[ignore = "requires DB_URL to a migrated Postgres"]
    async fn linked_event_is_enqueued_to_the_outbox() {
        use crate::db::outbox::Model as OutboxRow;
        use crate::models::{Gender, HumanName};

        let url = std::env::var("DB_URL").expect("DB_URL");
        let db = sqlx::PgPool::connect(&url).await.expect("connect");
        let from_pid = Uuid::new_v4();
        let to_ref = format!("worker:{}", Uuid::new_v4());
        let (kind, to) = validate_edge("same_identity", &to_ref).expect("valid");
        let edge = NewEdge {
            from_pid,
            kind: kind.as_str().to_string(),
            to_ref: to.to_string(),
            role: None,
            confidence: Some(1.0),
            provenance: "operator".to_string(),
            valid_from: None,
            valid_to: None,
        };
        let person = Person::new(
            HumanName {
                use_type: None,
                family: "Smith".to_string(),
                given: vec!["John".to_string()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Male,
        );

        // The `outbox` path: upsert + enqueue the `linked` envelope in one txn.
        let mut txn = db.begin().await.expect("begin");
        let link = entity_links::upsert(&mut *txn, &edge)
            .await
            .expect("upsert");
        enqueue_link_event(&mut txn, &person, &link, Some("actor-1"), EventKind::Linked)
            .await
            .expect("enqueue linked event");
        txn.commit().await.expect("commit");

        // A `linked` outbox row exists for this originating person, carrying
        // the §4.2 edge detail in its payload `data`.
        let rows = OutboxRow::rows_for(&db, from_pid, Some("linked"))
            .await
            .expect("query outbox");
        let row = rows.first().expect("a linked outbox row for the person");
        assert_eq!(row.payload["kind"], "linked");
        assert_eq!(row.payload["data"]["edge_kind"], "same_identity");
        assert_eq!(row.payload["data"]["to_ref"], to_ref);
        assert_eq!(row.actor.as_deref(), Some("actor-1"));
    }
}
