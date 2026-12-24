# Cross-service entity linking — design

How the Main X Index family represents **typed links between records that
live in different services** — e.g. "this person *is the same human as*
that worker", "this person *works at* that organization", "this case is
*about* that person". This is a design document: it fixes the reference
format, the storage topology, the event shape, the integrity lifecycle,
and the rollout, so each crate adopts it without re-litigating. It builds
directly on the [durable event bus](event-bus.md) (the aggregator is one
of its §9 consumers) and is distinct from the **within-entity**
`relationships` field on each domain model (§7 below).

## 1. Why change

Today every `relationships[]` is **within one entity** — a person relates
to another *person*, a place *contains* another *place*. There is no way
to say a person *is* a worker, or *works at* an organization, because
those records live in separate services with separate databases. The
federated index is meant to fan out across entities; the missing piece is
a cross-service edge.

The chosen shape is the **hybrid** topology: services own their link
**writes** locally (no service calls another), and a standalone **read-model
aggregator** consumes the event stream to build the queryable graph. This
keeps writes decoupled and gives one place to traverse the graph, at the
cost of eventual consistency and a reconciliation duty (§6, §8).

> Architecture chosen over the alternatives — a dedicated synchronous
> link service, or extending the within-entity `relationships` field — for
> local-write decoupling plus a first-class graph query surface. The two
> costs that shape this spec: **two sources of truth** (per-service writes
> + the aggregated graph → §8 reconciliation) and **eventual consistency**
> (→ §6 freshness). See §11 for the rejected options.

## 2. Goals & non-goals

**Goals**

- A typed, directed (or symmetric) edge between two records in different
  services, with provenance, confidence, and optional validity dates.
- **Local writes**: an entity service records its outbound edges in its
  own DB and never makes a cross-service call on the write path.
- **One queryable graph**: neighbours, paths, and a "single view" of one
  real-world identity, served by one aggregator.
- Integrity that tolerates target-service downtime (optimistic + async).
- Clean separation from within-entity matching (§7): cross-service links
  are **never** a match signal.

**Non-goals**

- Replacing within-entity `relationships` (those stay; they ARE matcher
  signals — §7).
- Strong write-time referential integrity (no FK across services; §5).
- Event sourcing — Postgres per service stays the system of record; the
  aggregator's graph is a derived read-model.
- A shared runtime library — only the `EntityRef` value type and the edge-
  kind registry were meant to be shared *contracts*, copied per project
  (drift-accepted, same posture as [event-bus.md](event-bus.md)
  `mxi-events`). **In practice this was never what happened**: see §12's
  resolved open question below — `entity-ref` is a real Cargo `path`
  dependency embedded by eight crates today.

## 3. The `EntityRef` — the one shared contract

A record in another service is named by an opaque **URN string**:

```
<entity_type>:<id>          e.g.  person:0c4f1e2a-…
                                  organization:9a2f-…
                                  courseinstance:7b3d-…   (type, not service)
```

- `entity_type` is globally unique across the family (`person`, `worker`,
  `organization`, `case`, `place`, `thing`, `event`, `course`,
  `courseinstance`, `care_pathway`). The owning **service** is a static
  `entity_type → service` lookup, so the ref need not encode the service.
  Multi-entity services (course hosts `course` + `courseinstance`) are why
  the **type**, not the service, is the discriminator.
- `id` is the record's public UUID (`pid`), matching the event envelope's
  `pid` ([event-bus.md §4](event-bus.md)).
- A tiny value type owns `parse` / `Display` and the `entity_type → service`
  map. It is pure data with no behaviour. The plan was to **copy it per
  project** rather than package it (drift is cheap; the format is frozen
  here) — but every real consumer so far has taken it as a Cargo `path`
  dependency on [`link/entity-ref-rust-crate`](../../link/entity-ref-rust-crate)
  instead, and nothing has forked it, so §12 now treats "depend on it" as
  the settled answer rather than a still-open lean.

```rust
pub struct EntityRef { pub entity_type: EntityType, pub id: Uuid }
// Display => "person:0c4f…"; FromStr parses & validates the type.
```

This single string is also what makes the aggregator's graph indexable: it
is one `TEXT` column, indexed on both endpoints.

## 4. Topology (the hybrid model)

```
 write path (local, per service — no cross-service calls)
 ┌── person-svc ──┐  ┌── worker-svc ─┐  ┌── org-svc ──┐  ┌── case-svc ──┐
 │ entity_links   │  │ entity_links  │  │ entity_links│  │ entity_links │
 │  (outbound)    │  │  (outbound)   │  │  (outbound) │  │  (outbound)  │
 │  + emit        │  │  + emit       │  │  + emit     │  │  + emit      │
 │  linked /      │  │  linked /     │  │  linked /   │  │  linked /    │
 │  unlinked      │  │  unlinked     │  │  unlinked   │  │  unlinked    │
 └──────┬─────────┘  └──────┬────────┘  └─────┬───────┘  └──────┬───────┘
        │ (outbox → bus, event-bus.md)        │                 │
        └───────────────┬─────────────────────┴─────────────────┘
                        ▼
            ┌── link-graph-service-with-axum ──────────────┐
            │  Fluvio consumer of ALL entity topics +      │
            │  the new linked/unlinked events              │
            │                                              │
            │  read-model: edges (bidirectional, indexed)  │
            │  + entity_presence (from created/deleted)    │
            │  verification (§5) · merge-repoint (§5.3)    │
            │  reconciliation (§8) · freshness (§6)        │
            │                                              │
            │  GET /neighbors /edges /single-view /freshness│
            └──────────────────────────────────────────────┘
```

### 4.1 Write side — `entity_links` (per participating service)

Each service that can *originate* an edge gets one table. This is its
**outbound** edges only; the inverse is the other endpoint's concern (and
the aggregator stores both directions). It is **separate** from the within-
entity `relationships` JSONB (§7).

```sql
CREATE TABLE entity_links (
    id           UUID PRIMARY KEY,
    from_pid     UUID NOT NULL,          -- this service's record (FK, local)
    kind         TEXT NOT NULL,          -- edge kind (§9 registry)
    to_ref       TEXT NOT NULL,          -- EntityRef URN of the far record
    role         TEXT,                   -- e.g. job title for employed_by
    confidence   DOUBLE PRECISION,       -- 1.0 operator-asserted; <1 suggested
    provenance   TEXT NOT NULL,          -- operator | import | matcher_suggested
    valid_from   DATE,                   -- affiliation start (nullable)
    valid_to     DATE,                   -- affiliation end ("former …")
    created_at   TIMESTAMPTZ NOT NULL,
    deleted_at   TIMESTAMPTZ,            -- soft-delete (withdrawn edge)
    UNIQUE (from_pid, kind, to_ref, valid_from)   -- idempotent upsert key
);
```

REST surface (per service, mirroring its existing controller style):

```
POST   /api/<plural>/{pid}/links        create/upsert an outbound edge
GET    /api/<plural>/{pid}/links        list this record's outbound edges
DELETE /api/<plural>/{pid}/links/{id}   soft-delete (emits unlinked)
```

The write is **optimistic** (§5): it stores the assertion and emits an
event; it does **not** call the target service. Verification status is not
a write-side property — it is the aggregator's view, because only the
aggregator sees both ends.

### 4.2 The `linked` / `unlinked` events

Two new `kind` values on the existing event envelope
([event-bus.md §4](event-bus.md)); same outbox/relay path, no new
transport. The envelope's `entity`/`pid` are the **from** side; the edge
detail rides in `data`:

```jsonc
{
  "entity": "person", "pid": "0c4f…", "kind": "linked",
  "data": {
    "edge_id": "…", "from_ref": "person:0c4f…", "to_ref": "organization:9a2f…",
    "edge_kind": "works_at", "role": "Nurse",
    "confidence": 1.0, "provenance": "operator",
    "valid_from": "2019-04-01", "valid_to": null
  }
}
```

`unlinked` carries `{edge_id}` (and the refs) so the aggregator can remove
the edge. Consumers dedupe on the envelope `event_id` (at-least-once
delivery, [event-bus.md §6](event-bus.md)).

### 4.3 Read side — `link-graph-service-with-axum` (the aggregator)

A new standalone axa service, modelled on the service-crate template but
**read-only to the world** (its writes are event-driven). It is the §9
consumer foreshadowed in [event-bus.md](event-bus.md).

```sql
-- the bidirectional, queryable graph (derived)
CREATE TABLE edges (
    edge_id      UUID PRIMARY KEY,       -- = source linked event's edge_id
    from_ref     TEXT NOT NULL,
    to_ref       TEXT NOT NULL,
    kind         TEXT NOT NULL,
    directed     BOOLEAN NOT NULL,
    role         TEXT,
    confidence   DOUBLE PRECISION,
    provenance   TEXT NOT NULL,
    valid_from   DATE, valid_to DATE,
    status       TEXT NOT NULL,          -- unverified | verified | dangling (§5)
    observed_at  TIMESTAMPTZ NOT NULL,   -- when the linked event was consumed
    source_event_id UUID NOT NULL
);
CREATE INDEX edges_from ON edges (from_ref, kind);
CREATE INDEX edges_to   ON edges (to_ref,   kind);   -- inverse lookups

-- existence oracle, fed by entity created/deleted events
CREATE TABLE entity_presence (ref TEXT PRIMARY KEY, alive BOOLEAN NOT NULL,
                              last_seq BIGINT NOT NULL);
```

- **Symmetric kinds** (`same_identity`) are canonicalised so that the
  lexicographically smaller ref is `from_ref`. Each side's assertion is its
  own row, with the asserting entity in `source_entity`: withdrawing one
  leaves the other, and reconciliation (§8) touches only its own source's
  rows. Reads return the pair once.
- **Neighbours** in both directions = index lookup on `from_ref` *and*
  `to_ref`. **Multi-hop** is a Postgres recursive CTE; v1 caps depth (§11).

Read API:

```
GET /api/neighbors/{ref}?kind=&direction=out|in|both&depth=1
GET /api/edges?from=&to=&kind=&status=
GET /api/single-view/{ref}     -- golden-record walk over same_identity + affiliations
GET /api/health/freshness      -- per-entity consumer lag (§6)
```

Every graph response carries an `as_of` timestamp (§6).

## 5. Integrity — optimistic + async verify

There is no foreign key across services, so referential integrity is a
**lifecycle**, not a write-time check:

```
write (local) → emit linked → aggregator: both endpoints present?
                                  ├ both alive          → verified
                                  ├ endpoint not yet seen→ unverified
                                  └ endpoint was deleted → dangling
```

- **No cross-service call on write.** The originating service accepts the
  edge and emits the event; latency and availability are unaffected by the
  target service's state.
- **Async verification.** The aggregator decides `status` from its
  `entity_presence` oracle, which is fed by every entity's `created` /
  `deleted` events. A target deleted *after* the edge was created flips the
  edge to `dangling` (surfaced, not silently broken) — the failure mode a
  synchronous write-time check could never catch.

### 5.1 Interim before the durable bus

The async oracle is only reliable once the [durable bus](event-bus.md) is
live; the current in-memory bus loses events on restart. Until then the
aggregator uses **lazy verify-on-read**: on a `neighbors`/`single-view`
query, any endpoint with unknown presence is resolved by a one-shot
`GET /{id}` to its source service and the verdict is cached in
`entity_presence`. This needs no durable log, at the cost of first-read
latency. The event-driven path supersedes it per-entity as topics go
durable.

### 5.2 Provenance & the suggestion queue

`provenance = matcher_suggested` edges (e.g. a cross-service
`same_identity` proposed by a future cross-service matcher) enter at
`confidence < 1.0` and surface in a **review queue** — the same pattern as
the existing within-service duplicate review. Operator confirmation
promotes them to `confidence = 1.0, provenance = operator`.

### 5.3 Merge repointing (why one aggregator helps)

Every entity service already publishes `merged {pid, merged_from}` on a
record merge. The aggregator consumes it and **repoints** every edge
referencing `merged_from` to `pid`, centrally, in one handler. (With
decentralised links this fix-up would have to fan out to every service
holding such an edge — a strong reason the graph is aggregated.)

**The originating service moves its own edges too.** In the merge
transaction, person, worker and case give each live outbound edge of the
merged record to the survivor, keeping its id, and emit `linked` for it
after `merged`. Where the survivor already holds the same
`(kind, to_ref, valid_from)`, live or withdrawn, the survivor's row
stands: the other edge is withdrawn and emits `unlinked`. So a
withdrawal on the survivor is never undone by a merge.

An edge another service holds that **points at** the merged record keeps
its `to_ref` there. The aggregator therefore **remembers each merge**
(`merge_redirects`) and stores every edge that arrives later, from a
topic or from a reconciliation pull, against the survivor. So the order in
which topics are read does not matter, and edges rebuilt from the services
name the survivor. A database rebuilt from nothing learns the merges only
from the `merged` events, so rebuild it by replaying the topics, or keep
`merge_redirects` when clearing the other tables.

### 5.4 Erasure

Erasing a record withdraws its outbound edges and emits `unlinked` for each,
then `deleted` if the record was live. Under the `outbox` transport these commit
with the erasure. They carry the tombstone name and no `role`. Without them the
aggregator keeps an edge that names an erased person.

## 6. Eventual consistency & freshness

The read-model trails the writes by the bus delivery lag. The spec makes
this **visible** rather than hiding it:

- `GET /health/freshness` returns, per entity topic, the `occurred_at` of
  the last consumed event and the lag versus now.
- Every graph response includes `as_of` = the read-model's freshness
  watermark, so a UI can show "graph as of 10:42:05" and explain why a
  just-created link is not yet present.

## 7. Relationship to within-entity matching (the partition rule)

This is the load-bearing rule that keeps cross-service links from
corrupting the matchers:

- **Within-entity `relationships`** (the `Vec<…Relationship>` on each
  domain model) stays exactly as is: same-service references, and **a
  matcher signal** — `relationships_score` is a Jaccard component in every
  matcher.
- **Cross-service links** live **only** in `entity_links`, the
  `linked`/`unlinked` events, and the aggregator. They are **never** stored
  in `relationships` and **never** fed to any matcher. A matcher scores
  two records' *sameness*; "person works at org" is not sameness evidence.
- The one permitted flow is the **reverse**: a confirmed `same_identity`
  edge MAY in future be *produced* by a cross-service matcher (roadmap),
  but is still not *consumed* by any within-entity matcher.

Each participating entity's domain model and matcher spec states this
partition explicitly so the boundary is not eroded by a later edit.

## 8. Reconciliation (the cost of two sources of truth)

Because the per-service `entity_links` and the aggregator's `edges` are two
stores, they can diverge (a dropped event, a relay bug). A periodic
reconciliation worker:

1. Pulls each service's authoritative `entity_links` (a bulk read endpoint
   or a topic replay from offset 0).
2. Diffs against the read-model `edges`.
3. Emits a **divergence metric** (count of edges present in one and not the
   other) and repairs the read-model.

Divergence is an SLO: steady-state should be ~0; a rising count is the
signal that the relay or a consumer is unhealthy.

## 9. v1 edge-kind registry

The edge kinds are a closed, centrally-defined set (in this doc + the
aggregator). Each kind fixes its endpoint types, direction, inverse,
whether it is time-bounded, and its sensitivity.

| Kind | From → To | Direction | Card. | Temporal | Inverse | Sensitivity |
|---|---|---|---|---|---|---|
| `same_identity` | person ↔ worker | symmetric | 1:1 | no | (self) | medium — identity assertion; operator-asserted/high-confidence |
| `works_at` / `member_of` | person → organization | directed | M:N | yes | `has_member` | medium |
| `employed_by` | worker → organization | directed | M:N | yes (+`role`) | `employs` | medium |
| `subject_of` / `about` | case → person | directed | M:N | sometimes | `is_subject_of` | **high** — see §10.1 |
| `continues_as` | care_pathway_instance → care_pathway_instance \| patient_flow_stay \| case | directed | M:N | yes | `continued_from` | **high** — see §10.2 |

Notes:
- `same_identity` is the **federation backbone**: it resolves one human
  across the general (person) and workforce (worker) registries and powers
  `single-view`. With `same_identity` + `employed_by`, a person's employer
  is *derivable* (person → worker → org).
- `continues_as` is the **journey** edge: one subject's passage from one
  episode into the next. It is what lets
  [time-based analysis](time-based-analysis.md) measure a journey that
  crosses a service boundary instead of stopping at it. It originates
  from a care-pathway **instance** — an enrolment, not the template,
  because a template is a document many journeys share and "this
  document continues as that one" means nothing.
- Adding a kind later (e.g. `course` `taught_by` `worker`) is just a new
  registry row + endpoint-type pair + inverse; the topology is unchanged.
  Adding `continues_as` (2026-08-24) also required two new **entity
  types** — `care_pathway_instance` and `patient_flow_stay` — the first
  of which is a sub-resource type like `courseinstance`, and the second
  of which is the first type owned by a **consumer application** rather
  than an index registry. That is deliberate and narrow: a journey does
  not stop at the registry boundary, so the far end has to be nameable.
  It does not make patient-flow a registry, and nothing about it is
  matchable.

## 10. Governance — the high-sensitivity kinds

Two v1 kinds are **high** sensitivity: `subject_of` (§10.1 below) and
`continues_as` (§10.2). Both assert something clinical or legal about a
named person, and both carry their owning service's full compliance
posture rather than the lighter affiliation one.

## 10.1 `case ↔ person`

The `subject_of` edge is itself **sensitive data**: it asserts a person is
the subject of a government case (benefits, legal, investigation). It
therefore carries the case service's compliance posture, not the lighter
affiliation posture:

- **Access control** on both creating and reading the edge — at least the
  authorisation required to read the case.
- **Audit** every read/write of these edges (the link, and any
  `single-view` that surfaces it), consistent with the case service's
  audit trail.
- **Privacy masking**: the aggregator's `single-view` and `neighbors`
  responses MUST honour the same masking/authorisation as the case service;
  an unauthorised caller does not learn that the edge exists.
- This is why `case ↔ person` was the first highest-governance v1 kind even
  though it is technically the same edge shape as the others.

## 10.2 The journey edge (`continues_as`)

"This patient's stroke pathway continued as that inpatient stay" is
clinical data about a named person, and a *set* of such edges is a map
of who moved between which services. It therefore carries the
care-pathway service's posture, not the affiliation one:

- **Authorised at the read-the-journey level.** Creating, listing and
  withdrawing an edge authorise against the instance's own pathway
  template attributes — including the `sensitive_setting` flag that
  covers mental-health and palliative pathways — so an edge on a
  mental-health journey is exactly as hard to touch as the journey.
- **Every write is audited** (`linked` / `unlinked`), in the same
  transaction as the edge under the durable transport. A committed edge
  without its event would leave the aggregator permanently unaware of a
  link that exists, and nothing downstream could tell.
- **The bulk reconciliation pull is a privileged read.** Surfacing every
  journey edge at once is a materially different disclosure from reading
  one, so it is gated as `destructive` — granted by the built-in default
  policy only to a machine peer (`svc=true`) or an admin. The same rule
  the case service applies to its `subject_of` dump.
- **The aggregator must honour the same masking.** A `single-view` or
  `neighbors` response that surfaces a journey edge tells the reader
  which services a patient passed through; an unauthorised caller must
  not learn the edge exists.

**A denial is reported as `404`, not `403`** (care-pathway, 2026-08-24).
A `403` answers the question the caller was not allowed to ask: "this
journey exists, and you may not see it" is itself a disclosure, and on a
mental-health or palliative pathway it is *the* disclosure. An empty
list and a denied read are deliberately indistinguishable, and the
traversal collapses a peer's `403` and `404` into one leg status for the
same reason — otherwise the leak reopens from the far side.

The cost is real: a misconfigured operator sees `404` where the truthful
answer is "your policy denies this". The **audit trail** carries the
denial, so the information is moved rather than lost. A `401` is left
alone — "you sent no credential" discloses nothing, and folding it into
`404` would leave an unauthenticated client retrying forever.

This trade is **not** made on the pathway record endpoints, which still
return `403`: a care-pathway template is a document, not a person, and
knowing one exists discloses nothing about anybody.

## 11. Rollout

1. **Contracts.** ✅ *Landed 2026-07-06* as the standalone reference crate
   [`link/entity-ref-rust-crate`](../../link/entity-ref-rust-crate) —
   `EntityType` (+ `service()` map), `EntityRef` (URN parse/`Display`/serde
   as one `TEXT` column), and the §9 `EdgeKind` registry
   (`is_symmetric`/`is_temporal`/`inverse`/`sensitivity`/`permits`). Pure,
   dependency-light, fully unit-tested; copy per project (or depend on it)
   as the other rollout steps land. No behaviour yet.
2. **Backbone.** Add `entity_links` write-side + `linked`/`unlinked` events
   to **person** and **worker**; ship `same_identity`.
   - **Partial / reordered — ✅ case `subject_of` write-side landed
     2026-07-10** as the **reference implementation**
     ([`case/case-service-with-axum`](../../case/case-service-with-axum):
     `entity_links` migration, `POST`/`GET`/`DELETE
     /api/cases/{pid}/links`, idempotent upsert, `linked`/`unlinked` on
     the additive `Envelope.data` via the transactional emit seam, §10
     read-the-case authz + audit, depends on the `entity-ref` crate). This
     deviates from the nominal step-2 wording (person + worker
     `same_identity` first): case is the first **axa** service that both
     *originates* a v1 edge (§9) AND already has the durable-bus
     outbox/streaming to emit the events, whereas person/worker are older
     axum-style services with no event bus. Their `same_identity`
     write-side therefore **awaits their own event infrastructure**; the
     contract and the emit pattern are now proven on case.
   - **✅ person `same_identity` write-side landed 2026-07-10**
     ([`person/person-service-with-axum`](../../person/person-service-with-axum):
     `entity_links` migration, `POST`/`GET`/`DELETE
     /api/persons/{id}/links`, idempotent upsert, plus the aggregator's
     reconciliation pull `GET /api/persons/links[?since=]` returning the
     canonical §4.2 `{ "edges": [EdgeDetail…] }`; `validate_edge` accepts
     only `same_identity` person → worker; person record-level authz +
     audit; depends on the `entity-ref` crate). The bulk endpoint is the
     sync path — cross-service `linked`/`unlinked` **event** emission is
     deferred (person's durable `Envelope` has no link kind/`data`).
     **Worker's symmetric side is the remaining follow-up.**
3. **Aggregator.** Stand up `link-graph-service-with-axum` consuming the
   in-memory→outbox stream; `neighbors` + `single-view` reads; lazy
   verify-on-read (§5.1).
4. **Affiliations.** Add `person↔org` and `worker↔org`; then `case↔person`
   with its §10 authz/audit/masking story.
   - **✅ care-pathway `continues_as` write-side landed 2026-08-24.** The
     journey edge (§9), with `entity_links` + `POST`/`GET`/`DELETE
     /api/instances/{pid}/links`, the aggregator's reconciliation pull
     `GET /api/instances/links[?since=]`, idempotent upsert, and
     `linked`/`unlinked` events emitted on the additive `Envelope.data`
     through the transactional emit seam. This is the **third**
     originating service, and the first whose edges exist to serve a
     measurement rather than an identity or affiliation question.
5. **Hardening.** Reconciliation worker (§8) + freshness metrics (§6); flip
   to the durable bus per entity as Fluvio topics go live (§5.1).

## 12. Open questions

- **Symmetric-write ownership.** For `same_identity`, may either side
  assert (person *or* worker), with the aggregator canonicalising and
  deduping on the ordered pair? (Lean: yes — both emit; dedupe on canonical
  pair.)
- ~~**Shared `mxi-links` crate** vs copy-per-project for `EntityRef` + the
  registry. (Lean: copy until a second non-aggregator consumer exists —
  same call as `mxi-events`.)~~ — RESOLVED by practice, not decision: no
  crate ever copied it. Every consumer added `entity-ref = { path =
  "../../link/entity-ref-rust-crate" }` instead — a real shared
  dependency, contrary to §2/§3's stated plan. As of 2026-08-04 that is
  eight crates: `link-graph-service-with-axum` (the aggregator), the
  three edge-originating services (person, worker, case), and four
  consumer apps that hadn't been designed yet when this doc was written
  (contact-relationship-management, content-management-system,
  patient-flow, workforce-planning-management) — each importing
  `EntityRef`/`EntityType` in its own `validation.rs`/`clients.rs` to
  validate and dereference cross-service refs, not to originate edges.
  `mxi-links` (a *packaged*, crates.io-published crate) is still not
  built; "depend on the in-tree crate via a path" is the de facto
  answer and is cheap enough that formalising it further has not been
  worth doing.
- **Traversal depth.** Cap `neighbors` at depth 1–2 in v1, or expose
  arbitrary-depth recursive CTE? (Lean: cap at 2; revisit with real query
  patterns.)
- **Bulk-read vs replay** for reconciliation (§8) — a per-service
  `GET /links?since=` endpoint, or a topic replay? (Lean: replay once the
  bus is durable; a bulk endpoint in the interim.)

## 13. Rejected alternatives

- **Dedicated synchronous link service** — services write straight to a
  central link store; strong consistency and the simplest single graph, but
  every link write becomes a cross-service call (write availability coupled
  to the link service). Rejected for write coupling.
- **Extend within-entity `relationships`** — cheapest (no new service) but
  pollutes the matcher signal (every matcher would have to partition
  scored/unscored kinds — 9 crates, a permanent footgun), gives no global
  graph (fan-out reads), and erodes the federation boundary. Rejected on
  §7 grounds.
