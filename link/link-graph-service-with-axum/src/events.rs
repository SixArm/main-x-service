//! Event decode + the internal **apply seam** (spec §2.1 / §6 FR-1/2).
//!
//! [`apply_event`] is the single function a future bus consumer (or the
//! DB-gated integration tests) calls to fold one event envelope into the
//! read-model: `created`/`deleted` → presence, `linked` → edge upsert,
//! `unlinked` → edge removal, `merged` → central edge repointing onto the
//! survivor (spec §13 T-9 / design §5.3). Every consumed event advances
//! the per-topic freshness watermark. The real Fluvio consumer
//! ([`crate::consumer`], spec §13 T-6) calls [`apply_event_idempotent`],
//! which wraps [`apply_event`] with a `processed_events` dedup check
//! under at-least-once delivery (event-bus.md §6). Lazy verify-on-read
//! remains a separate, still-live path (spec §13 T-10).

use std::fmt;

use axa::postgres_sqlx::Db;
use axa::prelude::*;
use chrono::{DateTime, FixedOffset, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Connection as _;
use uuid::Uuid;

use entity_ref::{EdgeKind, EntityRef, EntityType};

use crate::models::{consumer_offsets, edges, entity_presence, merge_redirects, processed_events};

/// The bus event envelope (event-bus.md §4), decoded for the aggregator.
/// Only the fields this service reads are modelled; unknown fields are
/// ignored. `entity` + `pid` name the **from** side of the event (or the
/// surviving record on `kind = "merged"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    /// The owning entity type token (`person`, `organization`, …).
    pub entity: String,
    /// The record's public UUID (the `from` side for link events, or the
    /// survivor for `merged` events).
    pub pid: Uuid,
    /// The event kind: `created` | `deleted` | `merged` | `linked` |
    /// `unlinked` | `updated` | …
    pub kind: String,
    /// The envelope id (idempotency key); optional in v1.
    #[serde(default)]
    pub event_id: Option<Uuid>,
    /// The per-entity monotonic sequence (bus offset), optional in v1.
    #[serde(default)]
    pub seq: Option<i64>,
    /// When the event occurred at the source (freshness watermark).
    #[serde(default)]
    pub occurred_at: Option<DateTime<FixedOffset>>,
    /// The canonical top-level `merged_from` UUID on `kind = "merged"`
    /// events (event-bus.md §4; emitted by person-service and
    /// worker-service). Backwards-compatible nested `data.merged_from` is
    /// also accepted; conflicting values between the two are rejected
    /// (GRAPH-1).
    #[serde(default)]
    pub merged_from: Option<Uuid>,
    /// The kind-specific payload (e.g. the §4.2 `linked` detail).
    #[serde(default)]
    pub data: serde_json::Value,
}

/// Deserialize an [`EdgeKind`] from its wire token, rejecting unknown
/// kinds (the registry is closed — spec §5.4).
fn de_edge_kind<'de, D>(d: D) -> std::result::Result<EdgeKind, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let s = String::deserialize(d)?;
    EdgeKind::from_token(&s)
        .ok_or_else(|| serde::de::Error::custom(format!("unknown edge_kind: {s:?}")))
}

/// The `linked` event `data` shape (cross-service-linking.md §4.2).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LinkedEvent {
    /// The edge id (primary key of the resulting `edges` row).
    pub edge_id: Uuid,
    /// The originating (`from`) endpoint.
    pub from_ref: EntityRef,
    /// The far (`to`) endpoint.
    pub to_ref: EntityRef,
    /// The edge kind (validated against the closed registry).
    #[serde(deserialize_with = "de_edge_kind")]
    pub edge_kind: EdgeKind,
    /// Optional role (e.g. job title for `employed_by`).
    #[serde(default)]
    pub role: Option<String>,
    /// Confidence in `[0,1]`.
    #[serde(default)]
    pub confidence: Option<f64>,
    /// Provenance wire token (stored verbatim; not interpreted in v1).
    pub provenance: String,
    /// Affiliation start (nullable).
    #[serde(default)]
    pub valid_from: Option<chrono::NaiveDate>,
    /// Affiliation end (nullable).
    #[serde(default)]
    pub valid_to: Option<chrono::NaiveDate>,
}

/// The `unlinked` event `data` shape (cross-service-linking.md §4.2):
/// the `edge_id` to remove, plus the refs for context.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct UnlinkedEvent {
    /// The edge id to remove.
    pub edge_id: Uuid,
    /// The originating endpoint (context; optional).
    #[serde(default)]
    pub from_ref: Option<EntityRef>,
    /// The far endpoint (context; optional).
    #[serde(default)]
    pub to_ref: Option<EntityRef>,
}

/// The `merged` event `data` shape (event-bus.md §4): the survivor is the
/// envelope's `entity`+`pid`; `merged_from` is the retired duplicate's
/// pid (same entity type).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MergedEvent {
    /// The public UUID of the record that was merged away (the duplicate).
    pub merged_from: Uuid,
}

/// The bus topic name for an entity: `mxi-<entity>-events`, with the
/// entity token's underscores written as hyphens, because Fluvio allows
/// only lowercase letters, digits and hyphens.
#[must_use]
pub fn topic_for(entity: &str) -> String {
    format!("mxi-{}-events", entity.replace('_', "-"))
}

/// The entity token named by a [`topic_for`] topic, or the whole string
/// if it does not match that shape. No entity token holds a hyphen, so
/// each one reads back as the underscore it was.
#[must_use]
pub fn entity_from_topic(topic: &str) -> String {
    topic
        .strip_prefix("mxi-")
        .and_then(|s| s.strip_suffix("-events"))
        .map_or_else(|| topic.to_string(), |token| token.replace('-', "_"))
}

/// Permanent payload decode / validation failure on an [`Envelope`].
/// Separated from database errors so the bus consumer can give malformed
/// records an explicit, observable disposition instead of retrying them
/// forever or conflating them with transient DB outages (GRAPH-2).
#[derive(Debug)]
pub enum EnvelopeDecodeError {
    /// `kind = "linked"` payload could not be decoded into [`LinkedEvent`].
    InvalidLinked(serde_json::Error),
    /// `kind = "unlinked"` payload could not be decoded into [`UnlinkedEvent`].
    InvalidUnlinked(serde_json::Error),
    /// `kind = "merged"` carried a non-UUID `data.merged_from`.
    InvalidMerged(serde_json::Error),
    /// `kind = "merged"` omitted `merged_from` at both top-level and `data`.
    MissingMergedFrom,
    /// `kind = "merged"` supplied different UUIDs at top-level `merged_from`
    /// and nested `data.merged_from` (GRAPH-1).
    ConflictingMergedFrom {
        /// Top-level `envelope.merged_from`.
        top_level: Uuid,
        /// Nested `envelope.data.merged_from`.
        nested: Uuid,
    },
}

impl EnvelopeDecodeError {
    /// Low-cardinality Prometheus label identifying the failure class.
    #[must_use]
    pub const fn reason_label(&self) -> &'static str {
        match self {
            Self::InvalidLinked(_) => "invalid_linked_payload",
            Self::InvalidUnlinked(_) => "invalid_unlinked_payload",
            Self::InvalidMerged(_) => "invalid_merged_payload",
            Self::MissingMergedFrom => "missing_merged_from",
            Self::ConflictingMergedFrom { .. } => "conflicting_merged_from",
        }
    }
}

impl fmt::Display for EnvelopeDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidLinked(err) => write!(f, "invalid linked payload: {err}"),
            Self::InvalidUnlinked(err) => write!(f, "invalid unlinked payload: {err}"),
            Self::InvalidMerged(err) => write!(f, "invalid merged payload: {err}"),
            Self::MissingMergedFrom => {
                write!(f, "merged envelope missing merged_from (top-level or data)")
            }
            Self::ConflictingMergedFrom { top_level, nested } => write!(
                f,
                "merged envelope has conflicting merged_from: top-level {top_level} != data {nested}"
            ),
        }
    }
}

impl std::error::Error for EnvelopeDecodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidLinked(err) | Self::InvalidUnlinked(err) | Self::InvalidMerged(err) => {
                Some(err)
            }
            Self::MissingMergedFrom | Self::ConflictingMergedFrom { .. } => None,
        }
    }
}

/// The parsed kind-specific payload of an [`Envelope`].
#[derive(Debug, Clone, PartialEq)]
pub enum DecodedPayload {
    /// `created` / `deleted` presence flip.
    Presence {
        /// `true` for `created`, `false` for `deleted`.
        alive: bool,
    },
    /// `linked` edge upsert.
    Linked(Box<LinkedEvent>),
    /// `unlinked` edge deletion.
    Unlinked(UnlinkedEvent),
    /// `merged` central repointing from `merged_from` onto the survivor.
    Merged {
        /// The retired duplicate's UUID.
        merged_from: Uuid,
    },
    /// Unknown or ignored kind (only advances the freshness watermark).
    Ignored,
}

/// An [`Envelope`] whose kind-specific payload has already been decoded and
/// validated (before opening a DB transaction).
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedEnvelope {
    /// Original envelope metadata (`entity`, `pid`, `kind`, `event_id`,
    /// `seq`, `occurred_at`).
    pub envelope: Envelope,
    /// Decoded kind-specific payload.
    pub payload: DecodedPayload,
}

/// Resolve `merged_from` for a `merged` envelope (GRAPH-1):
///
/// - Canonical top-level `envelope.merged_from` (event-bus.md §4; person
///   and worker producers) is accepted.
/// - Legacy nested `envelope.data.merged_from` is accepted for backwards
///   compatibility.
/// - When both are present and equal, that UUID is accepted.
/// - When both are present and differ, returns
///   [`EnvelopeDecodeError::ConflictingMergedFrom`].
/// - When neither is present, returns
///   [`EnvelopeDecodeError::MissingMergedFrom`].
fn resolve_merged_from(envelope: &Envelope) -> std::result::Result<Uuid, EnvelopeDecodeError> {
    let nested = match envelope.data.as_object().and_then(|m| m.get("merged_from")) {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => Some(
            serde_json::from_value::<Uuid>(value.clone())
                .map_err(EnvelopeDecodeError::InvalidMerged)?,
        ),
    };
    match (envelope.merged_from, nested) {
        (Some(top), None) => Ok(top),
        (None, Some(n)) => Ok(n),
        (Some(top), Some(n)) if top == n => Ok(top),
        (Some(top), Some(n)) => Err(EnvelopeDecodeError::ConflictingMergedFrom {
            top_level: top,
            nested: n,
        }),
        (None, None) => Err(EnvelopeDecodeError::MissingMergedFrom),
    }
}

impl DecodedEnvelope {
    /// Validate and decode the kind-specific payload of `envelope`.
    ///
    /// # Errors
    ///
    /// Returns [`EnvelopeDecodeError`] on malformed `linked`/`unlinked`/
    /// `merged` payloads or missing/conflicting `merged_from`.
    pub fn parse(envelope: Envelope) -> std::result::Result<Self, EnvelopeDecodeError> {
        let payload = match envelope.kind.as_str() {
            "created" => DecodedPayload::Presence { alive: true },
            "deleted" => DecodedPayload::Presence { alive: false },
            "linked" => {
                let ev: LinkedEvent = serde_json::from_value(envelope.data.clone())
                    .map_err(EnvelopeDecodeError::InvalidLinked)?;
                DecodedPayload::Linked(Box::new(ev))
            }
            "unlinked" => {
                let ev: UnlinkedEvent = serde_json::from_value(envelope.data.clone())
                    .map_err(EnvelopeDecodeError::InvalidUnlinked)?;
                DecodedPayload::Unlinked(ev)
            }
            "merged" => {
                if presence_ref(&envelope).is_some() {
                    let merged_from = resolve_merged_from(&envelope)?;
                    DecodedPayload::Merged { merged_from }
                } else {
                    DecodedPayload::Ignored
                }
            }
            _ => DecodedPayload::Ignored,
        };
        Ok(Self { envelope, payload })
    }
}

/// Fold one event envelope into the read-model — the internal apply seam
/// (spec §2.1). Dispatches by `kind`; every consumed event advances the
/// per-topic freshness watermark (spec §6 FR-1). Runs inside a single
/// transaction so every write for one event commits or rolls back together.
///
/// # Errors
///
/// Propagates decode errors (malformed `linked`/`unlinked`/`merged`
/// payloads, unknown `edge_kind`, conflicting `merged_from`) and any
/// database error.
pub async fn apply_event(db: impl Into<Db<'_>>, envelope: Envelope) -> Result<()> {
    let decoded =
        DecodedEnvelope::parse(envelope).map_err(|err| Error::Message(err.to_string()))?;
    let kind = decoded.envelope.kind.clone();
    let mut conn = db.into().acquire().await?;
    let mut txn = conn.begin().await?;
    apply_decoded_on(&mut txn, decoded).await?;
    txn.commit().await?;
    crate::metrics::Metrics::event_processed(&kind);
    Ok(())
}

/// An envelope's chrono instant as a jiff `Timestamp`, until the envelope
/// itself moves to jiff. The epoch stands in for an out-of-range instant.
fn to_jiff(t: DateTime<FixedOffset>) -> jiff::Timestamp {
    let nanos = i32::try_from(t.timestamp_subsec_nanos()).unwrap_or(0);
    jiff::Timestamp::new(t.timestamp(), nanos).unwrap_or(jiff::Timestamp::UNIX_EPOCH)
}

/// Fold a pre-validated [`DecodedEnvelope`] inside the caller's open
/// transaction so presence, edges, governed audit rows, and freshness
/// watermarks commit atomically together (GRAPH-2).
async fn apply_decoded_on(conn: &mut sqlx::PgConnection, decoded: DecodedEnvelope) -> Result<()> {
    let DecodedEnvelope { envelope, payload } = decoded;
    let occurred_at = envelope
        .occurred_at
        .unwrap_or_else(|| Utc::now().fixed_offset());
    let seq = envelope.seq.unwrap_or(0);

    match payload {
        DecodedPayload::Presence { alive } => {
            if let Some(r) = presence_ref(&envelope) {
                entity_presence::Model::mark(&mut *conn, &r, alive, seq).await?;
                // FR-10: a presence flip may change incident edge status.
                edges::Model::recompute_status_for(&mut *conn, &r).await?;
            } else {
                tracing::warn!(entity = %envelope.entity, "unknown entity token; presence skipped");
            }
        }
        DecodedPayload::Linked(ev) => {
            let source_event_id = envelope.event_id.unwrap_or(ev.edge_id);
            edges::Model::apply_linked(&mut *conn, &ev, source_event_id, occurred_at).await?;
            // Governed (case↔person) links are audited on write too, with
            // no actor (bus-driven) — design §10.
            if crate::auth::is_governed(ev.edge_kind) {
                crate::models::audit_log::Model::record(
                    &mut *conn,
                    &crate::models::audit_log::AuditContext::default(),
                    "apply_linked",
                    ev.edge_kind.as_str(),
                    &ev.from_ref.to_string(),
                    &ev.to_ref.to_string(),
                )
                .await?;
            }
        }
        DecodedPayload::Unlinked(ev) => {
            edges::Model::apply_unlinked(&mut *conn, ev.edge_id).await?;
        }
        DecodedPayload::Merged { merged_from } => {
            // Merge-repointing (spec §13 T-9 / design §5.3 / GRAPH-1): the
            // survivor is this envelope's ref; rewrite every edge
            // referencing the merged-away duplicate onto the survivor,
            // centrally.
            if let Some(survivor) = presence_ref(&envelope) {
                let merged_from = EntityRef::new(survivor.entity_type, merged_from);
                // Remember the merge for edges that arrive later (AUD-M25),
                // keeping edge writers out until this commits.
                merge_redirects::lock_for_merge(&mut *conn).await?;
                merge_redirects::record(&mut *conn, merged_from, survivor).await?;
                // The duplicate is retired; record it and move its edges.
                entity_presence::Model::mark(&mut *conn, &merged_from, false, seq).await?;
                let repointed =
                    edges::Model::repoint_all(&mut *conn, &merged_from, &survivor).await?;
                // The survivor is alive; edges now pointing at it may leave
                // `dangling` for `verified`/`unverified`.
                edges::Model::recompute_status_for(&mut *conn, &survivor).await?;
                tracing::debug!(%survivor, %merged_from, repointed, "merge repointed edges");
            } else {
                tracing::warn!(entity = %envelope.entity, "merged: unknown entity token; skipped");
            }
        }
        DecodedPayload::Ignored => {
            tracing::trace!(kind = %envelope.kind, "event kind ignored for graph state");
        }
    }

    let topic = topic_for(&envelope.entity);
    consumer_offsets::Model::record(&mut *conn, &topic, seq, to_jiff(occurred_at)).await?;
    Ok(())
}

/// Apply a pre-validated [`DecodedEnvelope`] atomically and idempotently
/// inside ONE PostgreSQL transaction (GRAPH-2):
///
/// 1. Atomically claims `event_id` in `processed_events` (`INSERT … ON
///    CONFLICT DO NOTHING`). If already claimed, returns `Ok(())` without
///    applying any writes or audit rows.
/// 2. Applies all projection writes (edges, presence, governed audit row,
///    freshness watermark) on the same transaction.
/// 3. Commits the transaction. Any failure rolls back the claim and all
///    writes together, so a retry after recovery converges cleanly with no
///    partial state and no duplicate audit entries.
///
/// # Errors
///
/// Propagates any database error; transaction is rolled back on error.
pub async fn apply_decoded_idempotent(
    db: impl Into<Db<'_>>,
    decoded: DecodedEnvelope,
) -> Result<()> {
    let kind = decoded.envelope.kind.clone();
    let event_id = decoded.envelope.event_id;
    let mut conn = db.into().acquire().await?;
    let mut txn = conn.begin().await?;
    if let Some(event_id) = event_id
        && !processed_events::Model::try_claim(&mut *txn, event_id).await?
    {
        tracing::trace!(%event_id, "duplicate event skipped (already processed)");
        return Ok(());
    }
    apply_decoded_on(&mut txn, decoded).await?;
    txn.commit().await?;
    crate::metrics::Metrics::event_processed(&kind);
    Ok(())
}

/// [`apply_event`], made safe under **at-least-once** bus delivery
/// (event-bus.md §6; GRAPH-2): decodes the envelope, then atomically claims
/// `event_id`, applies all read-model/audit/freshness writes, and commits
/// in one transaction.
///
/// An envelope with **no** `event_id` (the field is optional in v1 —
/// event-bus.md §4) cannot be deduped and is applied atomically in one
/// transaction without a `processed_events` claim.
///
/// # Errors
///
/// Propagates decode errors and any database error.
pub async fn apply_event_idempotent(db: impl Into<Db<'_>>, envelope: Envelope) -> Result<()> {
    let decoded =
        DecodedEnvelope::parse(envelope).map_err(|err| Error::Message(err.to_string()))?;
    apply_decoded_idempotent(db, decoded).await
}

/// The presence `EntityRef` for a `created`/`deleted` envelope, or `None`
/// when the entity token is not a known [`EntityType`].
fn presence_ref(envelope: &Envelope) -> Option<EntityRef> {
    EntityType::from_token(&envelope.entity).map(|t| EntityRef::new(t, envelope.pid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn topic_helpers_round_trip() {
        assert_eq!(topic_for("person"), "mxi-person-events");
        assert_eq!(entity_from_topic("mxi-person-events"), "person");
        assert_eq!(topic_for("care_pathway"), "mxi-care-pathway-events");
        assert_eq!(entity_from_topic("mxi-care-pathway-events"), "care_pathway");
        // Fluvio refuses any other character in a topic name (AUD-G13).
        for entity in entity_ref::EntityType::ALL {
            let topic = topic_for(entity.as_str());
            assert!(
                topic
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{topic}"
            );
            assert_eq!(entity_from_topic(&topic), entity.as_str());
        }
        // Non-matching input passes through unchanged.
        assert_eq!(entity_from_topic("weird"), "weird");
    }

    #[test]
    fn linked_event_decodes_with_typed_kind_and_refs() {
        let data = json!({
            "edge_id": "0c4f1e2a-0000-4000-8000-000000000001",
            "from_ref": "person:0c4f1e2a-0000-4000-8000-000000000002",
            "to_ref": "organization:0c4f1e2a-0000-4000-8000-000000000003",
            "edge_kind": "works_at",
            "role": "Nurse",
            "confidence": 1.0,
            "provenance": "operator",
            "valid_from": "2019-04-01",
            "valid_to": null
        });
        let ev: LinkedEvent = serde_json::from_value(data).unwrap();
        assert_eq!(ev.edge_kind, EdgeKind::WorksAt);
        assert_eq!(ev.from_ref.entity_type, EntityType::Person);
        assert_eq!(ev.to_ref.entity_type, EntityType::Organization);
        assert_eq!(ev.role.as_deref(), Some("Nurse"));
        assert_eq!(ev.provenance, "operator");
        assert_eq!(
            ev.valid_from,
            Some(chrono::NaiveDate::from_ymd_opt(2019, 4, 1).unwrap())
        );
        assert!(ev.valid_to.is_none());
    }

    #[test]
    fn linked_event_defaults_optional_fields() {
        let data = json!({
            "edge_id": "0c4f1e2a-0000-4000-8000-000000000001",
            "from_ref": "person:0c4f1e2a-0000-4000-8000-000000000002",
            "to_ref": "worker:0c4f1e2a-0000-4000-8000-000000000003",
            "edge_kind": "same_identity",
            "provenance": "import"
        });
        let ev: LinkedEvent = serde_json::from_value(data).unwrap();
        assert_eq!(ev.edge_kind, EdgeKind::SameIdentity);
        assert!(ev.role.is_none());
        assert!(ev.confidence.is_none());
        assert!(ev.valid_from.is_none());
    }

    #[test]
    fn linked_event_rejects_unknown_edge_kind() {
        let data = json!({
            "edge_id": "0c4f1e2a-0000-4000-8000-000000000001",
            "from_ref": "person:0c4f1e2a-0000-4000-8000-000000000002",
            "to_ref": "organization:0c4f1e2a-0000-4000-8000-000000000003",
            "edge_kind": "befriends",
            "provenance": "operator"
        });
        let err = serde_json::from_value::<LinkedEvent>(data).unwrap_err();
        assert!(err.to_string().contains("befriends"), "got: {err}");
    }

    #[test]
    fn linked_event_rejects_bad_ref_urn() {
        let data = json!({
            "edge_id": "0c4f1e2a-0000-4000-8000-000000000001",
            "from_ref": "widget:0c4f1e2a-0000-4000-8000-000000000002",
            "to_ref": "organization:0c4f1e2a-0000-4000-8000-000000000003",
            "edge_kind": "works_at",
            "provenance": "operator"
        });
        assert!(serde_json::from_value::<LinkedEvent>(data).is_err());
    }

    #[test]
    fn unlinked_event_decodes_with_optional_context_refs() {
        let full = json!({
            "edge_id": "0c4f1e2a-0000-4000-8000-000000000001",
            "from_ref": "person:0c4f1e2a-0000-4000-8000-000000000002",
            "to_ref": "organization:0c4f1e2a-0000-4000-8000-000000000003"
        });
        let ev: UnlinkedEvent = serde_json::from_value(full).unwrap();
        assert!(ev.from_ref.is_some() && ev.to_ref.is_some());

        let minimal = json!({ "edge_id": "0c4f1e2a-0000-4000-8000-000000000001" });
        let ev: UnlinkedEvent = serde_json::from_value(minimal).unwrap();
        assert!(ev.from_ref.is_none() && ev.to_ref.is_none());
    }

    #[test]
    fn envelope_decodes_and_resolves_presence_ref() {
        let env: Envelope = serde_json::from_value(json!({
            "entity": "person",
            "pid": "0c4f1e2a-0000-4000-8000-000000000009",
            "kind": "created",
            "seq": 7
        }))
        .unwrap();
        assert_eq!(env.kind, "created");
        assert_eq!(env.seq, Some(7));
        let r = presence_ref(&env).unwrap();
        assert_eq!(r.entity_type, EntityType::Person);
        assert_eq!(r.to_string(), "person:0c4f1e2a-0000-4000-8000-000000000009");

        // An unknown entity token resolves to no presence ref.
        let bad: Envelope = serde_json::from_value(json!({
            "entity": "widget", "pid": "0c4f1e2a-0000-4000-8000-000000000009", "kind": "created"
        }))
        .unwrap();
        assert!(presence_ref(&bad).is_none());
    }

    /// A journey edge from the care-pathway service parses into the same
    /// `LinkedEvent` as every other kind — the aggregator is generic over
    /// the registry, so a new kind needs no consumer change. This pins
    /// that, so a future narrowing of the parser would fail here rather
    /// than silently dropping journey edges on the floor.
    #[test]
    fn a_journey_edge_parses_like_any_other_kind() {
        let data = serde_json::json!({
            "edge_id": "33333333-3333-4333-8333-333333333333",
            "from_ref": "care_pathway_instance:44444444-4444-4444-8444-444444444444",
            "to_ref": "patient_flow_stay:55555555-5555-4555-8555-555555555555",
            "edge_kind": "continues_as",
            "role": null,
            "confidence": 1.0,
            "provenance": "operator",
            "valid_from": "2026-01-01",
            "valid_to": null
        });
        let ev: LinkedEvent = serde_json::from_value(data).expect("journey edge parses");
        assert_eq!(ev.edge_kind, EdgeKind::ContinuesAs);
        assert_eq!(
            ev.from_ref.entity_type,
            entity_ref::EntityType::CarePathwayInstance
        );
        assert_eq!(
            ev.to_ref.entity_type,
            entity_ref::EntityType::PatientFlowStay
        );
        assert_eq!(ev.provenance, "operator");
    }

    #[test]
    fn merged_envelope_accepts_canonical_top_level_person_and_worker_shape() {
        let survivor = Uuid::from_u128(10);
        let duplicate = Uuid::from_u128(11);
        for entity in ["person", "worker"] {
            // Exact shape emitted by person-service / worker-service Envelope::for_merge:
            // top-level `merged_from`, no `data` field.
            let raw = json!({
                "event_id": Uuid::from_u128(12).to_string(),
                "schema_version": 1,
                "entity": entity,
                "kind": "merged",
                "pid": survivor.to_string(),
                "seq": 3,
                "name": "Example Record",
                "merged_from": duplicate.to_string(),
            });
            let env: Envelope = serde_json::from_value(raw).expect("envelope decodes");
            let decoded = DecodedEnvelope::parse(env).expect("merged decodes");
            assert_eq!(
                decoded.payload,
                DecodedPayload::Merged {
                    merged_from: duplicate
                }
            );
        }
    }

    #[test]
    fn merged_envelope_accepts_legacy_nested_and_matching_both() {
        let survivor = Uuid::from_u128(20);
        let duplicate = Uuid::from_u128(21);

        let nested: Envelope = serde_json::from_value(json!({
            "entity": "person",
            "pid": survivor.to_string(),
            "kind": "merged",
            "data": { "merged_from": duplicate.to_string() },
        }))
        .unwrap();
        assert_eq!(
            DecodedEnvelope::parse(nested).unwrap().payload,
            DecodedPayload::Merged {
                merged_from: duplicate
            }
        );

        let matching: Envelope = serde_json::from_value(json!({
            "entity": "person",
            "pid": survivor.to_string(),
            "kind": "merged",
            "merged_from": duplicate.to_string(),
            "data": { "merged_from": duplicate.to_string() },
        }))
        .unwrap();
        assert_eq!(
            DecodedEnvelope::parse(matching).unwrap().payload,
            DecodedPayload::Merged {
                merged_from: duplicate
            }
        );
    }

    #[test]
    fn merged_envelope_rejects_conflicting_or_missing_merged_from() {
        let survivor = Uuid::from_u128(30);
        let dup_a = Uuid::from_u128(31);
        let dup_b = Uuid::from_u128(32);

        let conflicting: Envelope = serde_json::from_value(json!({
            "entity": "person",
            "pid": survivor.to_string(),
            "kind": "merged",
            "merged_from": dup_a.to_string(),
            "data": { "merged_from": dup_b.to_string() },
        }))
        .unwrap();
        let err = DecodedEnvelope::parse(conflicting).unwrap_err();
        assert_eq!(err.reason_label(), "conflicting_merged_from");

        let missing: Envelope = serde_json::from_value(json!({
            "entity": "person",
            "pid": survivor.to_string(),
            "kind": "merged",
        }))
        .unwrap();
        let err = DecodedEnvelope::parse(missing).unwrap_err();
        assert_eq!(err.reason_label(), "missing_merged_from");
    }
}
