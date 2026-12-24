## 10. Persistence

PostgreSQL via **sqlx**, with no ORM (since 2026-11-07, §13 T-38;
[`spec/tech-stack/index.md`](../../../spec/tech-stack/index.md) §5).
**Every statement the service runs is in `src/models/`**, one module
per table, as a `sqlx::query!` / `query_as!` / `query_scalar!` literal
compile-checked against the committed `.sqlx/` (`SQLX_OFFLINE=true` in
CI and the image; `scripts/ci-check.sh test-db` runs `cargo sqlx
prepare --check` against the migrated schema). There is no dynamic
SQL: no `QueryBuilder`, `raw_sql` or `AssertSqlSafe`, so this crate has
no `ci/sql-allowlist.txt` entry. The optional filters of `neighbors`
and `GET /api/edges` are static parameters, `($4::text IS NULL OR kind
= $4)` and `(($2 AND from_ref = $1) OR ($3 AND to_ref = $1))` for the
direction. The bounded `neighbors` traversal (§9.2) is a breadth-first
walk in Rust over that one lookup, not a recursive CTE. `ctx.db` is
axa's `sqlx::PgPool` (axa's `sqlx` feature). Every helper takes an
`axa::sqlx::Db` (the pool, or a connection the caller holds), and
`apply_event` runs all the statements of one event on one connection.

The schema is the hand-written SQL under `migrations/`, ten
reversible `<version>_<name>.up.sql` / `.down.sql` pairs (edges, entity
presence, consumer offsets, audit log, the audit digests and MAC,
processed events, suggestion runs, dead letters, merge redirects, the
edge source entity), embedded by `sqlx::migrate!` and
recorded in `_sqlx_migrations`. `db migrate | down [steps] | reset |
status` run through `axa::sqlx`.

All tables here hold a **derived read-model**; none is a system of
record. The whole schema is reconstructable from a topic replay
(§7 NFR-4).

### 10.1 `edges` — the bidirectional, queryable graph

```sql
CREATE TABLE edges (
    edge_id      UUID PRIMARY KEY,       -- = source linked event's edge_id
    from_ref     TEXT NOT NULL,          -- EntityRef URN; canonical "from"
    to_ref       TEXT NOT NULL,          -- EntityRef URN
    kind         TEXT NOT NULL,          -- closed registry (§5.4 / design §9)
    directed     BOOLEAN NOT NULL,       -- false for symmetric kinds
    role         TEXT,                   -- e.g. job title for employed_by
    confidence   DOUBLE PRECISION,       -- 1.0 operator-asserted; <1 suggested
    provenance   TEXT NOT NULL,          -- operator | import | matcher_suggested
    valid_from   DATE,
    valid_to     DATE,
    status       TEXT NOT NULL,          -- unverified | verified | dangling
    observed_at  TIMESTAMPTZ NOT NULL,   -- when the linked event was consumed
    source_event_id UUID NOT NULL,
    source_entity TEXT                   -- entity type that asserted it; NULL = unknown
);
CREATE INDEX edges_from ON edges (from_ref, kind);
CREATE INDEX edges_to   ON edges (to_ref,   kind);   -- inverse lookups
CREATE INDEX edges_status ON edges (status);          -- /edges?status= + metrics
```

- **Symmetric kinds** (`same_identity`) are stored with the
  lexicographically smaller ref as `from_ref` (§6 FR-6). A row is one
  service's assertion, so a pair both sides asserted has two rows. Reads
  return it once; the edge-count gauge counts both rows.
- **`source_entity`** is the type of the event's own `from_ref`, taken
  before canonicalising, and scopes reconciliation (§6 FR-21). It is not
  on the wire. Directed edges stored before the column existed were
  backfilled from `from_ref`. Older symmetric edges stay `NULL` until the
  first pass of either endpoint's service: an edge that service claims is
  its own, and any other is the other endpoint's, whose own pass removes
  it if it is stale.
- **Neighbours** in both directions = an index lookup on `from_ref`
  *and* `to_ref`. **Multi-hop** is a Postgres recursive CTE; v1 caps
  depth (§16).

### 10.2 `entity_presence` — the existence oracle

```sql
CREATE TABLE entity_presence (
    ref       TEXT PRIMARY KEY,          -- EntityRef URN
    alive     BOOLEAN NOT NULL,          -- created => true; deleted => false
    last_seq  BIGINT NOT NULL            -- per-entity_pid monotonic (envelope seq)
);
```

Fed by every entity's `created` / `deleted` events (§6 FR-8); the source
of the edge `status` lifecycle (§6 FR-9/10) and of lazy verify-on-read
caching (§6 FR-11).

### 10.3 Consumer offsets & dedup

```sql
CREATE TABLE consumer_offsets (
    topic      TEXT PRIMARY KEY,         -- mxi-<entity>-events
    offset_val BIGINT NOT NULL,          -- last committed bus offset
    last_occurred_at TIMESTAMPTZ NOT NULL -- freshness watermark source (§6 FR-16/17)
);

CREATE TABLE processed_events (
    event_id   UUID PRIMARY KEY,         -- envelope event_id; idempotency key
    processed_at TIMESTAMPTZ NOT NULL
);
```

`processed_events` enforces idempotency under at-least-once delivery
(§6 FR-2); a periodic retention worker trims old rows
(`LINK_GRAPH_PROCESSED_EVENTS_RETENTION_DAYS`, default 7). `consumer_offsets`
holds per-topic position and the freshness watermark backing `as_of`.

**Resume position (BUS-2, §13 T-6): delegated to Fluvio, not this
table.** The real consumer (`src/consumer.rs`) resumes each topic via
Fluvio's own **named-consumer offset management**
(`offset_consumer("link-graph-<topic>")` +
`OffsetManagementStrategy::Manual`), which the SC persists and resumes
server-side across restarts — the idiomatic mechanism for exactly what
this row's "per-topic offset resume" originally asked for, rather than
this crate reconstructing it against `offset_val`.
`Offset::beginning()` is only the fallback for a brand-new named
consumer that has never committed a position.

This leaves `offset_val` exactly what `apply_event` has always written
to it: the envelope's own per-`entity_pid` `seq` — read now as a
freshness/diagnostic value ("last committed **event**"), not a literal
Fluvio partition byte offset. Threading a real Fluvio-record offset
through `apply_event` instead would have touched roughly two dozen
existing test call sites for no behavioural gain, since resume does not
depend on it. Idempotency (`processed_events`) is a second, independent
layer required regardless of which mechanism resumes a topic, since
delivery is at-least-once either way.

**A record that can never apply is kept, not dropped** (repo AUD-G4).
`consumer::process_record` decides each record's fate before its offset is
committed:

| Record | Offset | Kept |
|---|---|---|
| applied, or already processed | committed | — |
| unreadable envelope or payload | committed | `dead_letters` |
| refused by the database for its value (SQLSTATE class 22, e.g. a NUL in a text field) | committed | `dead_letters` |
| any other apply failure | **not** committed; redelivered | — |
| `dead_letters` insert fails | **not** committed; redelivered | — |

`dead_letters` holds the topic, partition, offset, reason, error and the
record's bytes unchanged, once per record. It has no read API and no
automatic purge or replay: an operator inspects it and deletes what is
dealt with. A kept payload can hold personal data, so erasure and access
requests must include this table.

### 10.4 Governance / audit (for `case ↔ person`)

```sql
CREATE TABLE audit_log (                  -- reads & state changes touching subject_of/about
    id          UUID PRIMARY KEY,
    actor       TEXT,                      -- bearer sub, if any
    action      TEXT NOT NULL,             -- read_edge | read_single_view | apply_linked | …
    edge_kind   TEXT,
    from_ref    TEXT, to_ref TEXT,
    occurred_at TIMESTAMPTZ NOT NULL,
    user_ip     TEXT, user_agent TEXT
);
```

Inherits the case service's audit posture (§6 FR-19, §12).

`user_ip` holds what `axa::client::ClientAddr` resolved: the connecting peer,
or, when that peer is listed in `TRUSTED_PROXIES`, the rightmost
`X-Forwarded-For` entry not written by a listed proxy. A caller cannot choose
it by sending the header. With `TRUSTED_PROXIES` unset, a service behind a proxy
records the proxy's address. It is `NULL` on a bus-driven write, where no
request exists.

### 10.5 Time types

`chrono`, through sqlx's `chrono` feature (never its `time` feature:
with both on, sqlx 0.9.0's macros warn on every timestamp column).
Timestamps are `DateTime<FixedOffset>` and dates `NaiveDate`, read with
`"col: _"` overrides, so the rows the graph endpoints serialize carry
RFC 3339 timestamps with an explicit offset and ISO dates (OQ-5,
resolved).

### 10.6 What is NOT persisted here

- No `entity_links` (that is the per-service **write-side** table,
  design §4.1 — authoritative, lives in each entity service; this
  service only diffs against it during reconciliation, §6 FR-21).
- No within-entity `relationships` (those stay on each domain model;
  the partition rule, design §7).
- No `review_queue` — a `matcher_suggested` candidate's review/promotion
  state lives entirely in **person's** own `review_queue` table (§6.8,
  §10.7 below). This service is not where a suggestion is decided.

### 10.7 `suggestion_runs` — cross-service suggestion job audit (LNK-4)

```sql
CREATE TABLE suggestion_runs (
    id                  UUID PRIMARY KEY,
    started_at          TIMESTAMPTZ NOT NULL,
    completed_at        TIMESTAMPTZ NOT NULL,
    persons_fetched     BIGINT NOT NULL,
    workers_fetched     BIGINT NOT NULL,
    candidates          BIGINT NOT NULL,
    posted              BIGINT NOT NULL,
    failed              BIGINT NOT NULL,
    dropped             BIGINT NOT NULL,
    max_candidates      BIGINT NOT NULL,
    max_edges_per_run   BIGINT NOT NULL
);
CREATE INDEX suggestion_runs_completed_at ON suggestion_runs (completed_at);
```

Migration `m20260804_000001_suggestion_runs` (T-33); model
`src/models/suggestion_runs.rs`, `Model::record`. One row per
**completed** suggestion pass (§6 FR-28) — a pass that fails at the
fetch step records nothing, matching `run_periodic`'s existing
log-and-retry posture for that case. This is a **history**, not a
last-value slot (contrast the reconciliation worker, §10.6, whose
summary lives only in a live Prometheus gauge — sufficient there
because only the *current* divergence matters; insufficient here,
since OQ-9(d) asks the suggestion job's summary to survive a missed
scrape or a restart). A `link_graph_suggestion_last_run` gauge vec
(labelled `stat`) mirrors the latest row's counts for live/alertable
visibility on top of this durable history. Distinct from `audit_log`
(§10.4): `audit_log` records governed-edge **access** (who read/wrote
a `subject_of`/`about` edge); `suggestion_runs` records **job
run** counts, unrelated to `case ↔ person` governance.

### 10.8 `merge_redirects` — records merged away (AUD-M25)

`from_ref` (primary key) and `to_ref`, the newest survivor: a later merge
of the survivor moves earlier rows along. A `merged` event writes it, and
every edge written afterwards has both endpoints resolved through it. A
merge writer holds an exclusive advisory lock and edge writers a shared one,
so neither misses the other. It holds record references only.
