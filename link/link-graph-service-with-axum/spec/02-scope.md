## 2. Scope

### 2.1 In scope

- **Bus consumption.** Subscribe to every entity topic
  (`mxi-<entity>-events`,
  [event-bus.md §7](../../../agents/share/event-bus.md#7-topics-partitioning-config))
  and process the `created`, `deleted`, `merged`, `linked`, and
  `unlinked` event kinds. Idempotent on the envelope `event_id`
  ([event-bus.md §6](../../../agents/share/event-bus.md#6-delivery-semantics)).
- **Edge read-model.** Maintain the bidirectional `edges` table,
  indexed on both `from_ref` and `to_ref`, populated from `linked`
  events and pruned by `unlinked` events.
- **Symmetric canonicalisation.** `same_identity` (symmetric) is
  stored with the lexicographically smaller ref as `from_ref`,
  whichever side asserted it, and a pair both sides asserted is served
  **once** (§6 FR-6).
- **Presence oracle.** Maintain `entity_presence`, fed by every
  entity's `created` / `deleted` events, as the source for the
  integrity lifecycle.
- **Integrity lifecycle.** Compute and surface edge `status` —
  `unverified | verified | dangling` — from `entity_presence`
  ([design §5](../../../agents/share/cross-service-linking.md#5-integrity--optimistic--async-verify)).
- **Lazy verify-on-read (interim).** Until the durable bus lands,
  resolve unknown endpoint presence with a one-shot `GET /{id}` to the
  source service and cache the verdict
  ([design §5.1](../../../agents/share/cross-service-linking.md#51-interim-before-the-durable-bus)).
- **Merge repointing.** Consume `merged{pid, merged_from}` and rewrite
  every edge referencing `merged_from` to `pid`
  ([design §5.3](../../../agents/share/cross-service-linking.md#53-merge-repointing-why-one-aggregator-helps)).
- **Read API.** `GET /api/neighbors/{ref}`, `GET /api/edges`,
  `GET /api/single-view/{ref}`, `GET /api/health/freshness` —
  every graph response carrying an `as_of` watermark.
- **Reconciliation worker.** Periodically diff the read-model against
  each service's authoritative `entity_links` and emit a divergence
  metric
  ([design §8](../../../agents/share/cross-service-linking.md#8-reconciliation-the-cost-of-two-sources-of-truth)).
- **Governance for `case ↔ person`.** Access control, audit, and
  privacy masking on the `subject_of` / `about` edge, matching the case
  service's posture
  ([design §10](../../../agents/share/cross-service-linking.md#10-governance--case--person)).
- **Cross-service `same_identity` suggestion (LNK-4).** A periodic
  aggregator-hosted job (`src/suggest/`) compares person and worker
  records (blocked, scored `IdentityProbe` pairs) and `POST`s
  `matcher_suggested` `same_identity` candidates to person's own
  write API; review/promotion happens in person's existing
  `review_queue`, not here. See §5.5, §6.8, and
  [`spec/16-open-questions.md`](16-open-questions.md) OQ-9.
- **Observability.** Tracing + OpenTelemetry OTLP; Prometheus metrics
  including consumer lag and reconciliation divergence.
- PostgreSQL persistence via sqlx (no ORM), with plain-SQL migrations.

### 2.2 Out of scope (MVP)

- **Link writes.** Edge creation / withdrawal stays in the owning
  entity service (design §4.1); this service is read-only to the world.
- **Within-entity matching.** No `person_matcher` / `worker_matcher`
  embeds here; cross-service edges are never fed to either (design §7).
  **Landed, no longer out of scope:** the LNK-4 cross-service
  `same_identity` **suggestion** comparator (`src/suggest/`) *is* part
  of this service (§2.1 above) — it produces `matcher_suggested` edges
  as a peer-API client, never consumes an edge into a within-entity
  matcher.
- **Arbitrary-depth traversal.** v1 caps `neighbors` depth (OQ in §16);
  unbounded recursive CTE is deferred.
- **A dedicated suggestion-review UI/endpoint of this service's own.**
  `provenance = matcher_suggested` review (design §5.2) **now has a
  real workflow** (LNK-4, T-32) — but it lives entirely in **person's**
  existing `review_queue` table and endpoints, not here. This service
  stores and exposes `provenance` / `confidence` on the read side
  (`GET /edges?status=unverified`) as a read-only discovery
  convenience only.
- **gRPC API** (stub only).
- **FHIR mapping** (no FHIR resource models a cross-service link).
- **New edge kinds** beyond the v1 closed registry (design §9). Adding
  a kind is a future registry-row change, not MVP work.
