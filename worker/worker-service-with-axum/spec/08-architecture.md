## 8. Architecture

### 8.1 Module layout

```
src/
├── api/
│   ├── mod.rs               # ok, ApiProblem (responses)
│   ├── rest/                # REST API (Axum) — 15 endpoints
│   ├── fhir/                # FHIR R5 Worker resource
│   └── grpc/                # real Tonic server (T-6): mod.rs (serve + generated
│                             # proto module) + service.rs (WorkerGrpcService)
├── models/                  # Worker, HumanName, Identifier, …
├── db/                      # all SQL: sqlx row structs, repositories, audit, outbox, erasure
├── matching/                # algorithms + scoring + phonetic
├── search/                  # Tantivy index + query
├── streaming/               # EventProducer trait + InMemoryEventPublisher
├── validation/              # boundary validators + normalisers
├── privacy/                 # masking + GDPR export + consent
├── config/                  # env loading + Config struct
├── error.rs
└── lib.rs
```

### 8.2 Layering rules

- `api/*` depends on `db`, `matching`, `search`, `streaming`,
  `validation`, `privacy`.
- `matching` and `search` MUST NOT depend on `api` or `db`
  repositories.
- `db` MUST NOT depend on `api`.
- `models` are leaves.

### 8.3 Trait-based abstraction

| Trait | Implementations |
|---|---|
| `WorkerRepository` | `PgWorkerRepository` (sqlx) |
| `WorkerMatcher` | `ProbabilisticMatcher`, `DeterministicMatcher` |
| `EventProducer` | `InMemoryEventPublisher` (Fluvio planned) |
| `EventConsumer` | stub |

### 8.4 Application state

`AppState` (`src/api/rest/state.rs`) holds `db`, `worker_repository`,
`event_publisher`, `audit_log`, `search_engine`, `matcher`, `config`.

### 8.5 Data flow

**Create:** HTTP POST → Validation → Duplicate detection → Repository
INSERT and audit row → commit → Event Publish → Search Index → Response.

**Match:** HTTP POST → Search engine (blocking candidates) →
Repository GET → `Matcher::find_matches` → score + classify → Response.

**Merge:** HTTP POST → lock both, then read them → authorize → transfer data
→ update survivor → soft-delete duplicate → audit → commit → publish `Merged` →
update index → Response, masked for the caller.

**Link:** HTTP POST `/api/workers/{pid}/links` → validate edge kind +
`EntityRef` → upsert `entity_links` row (optimistic; **no** cross-service
call) → publish `linked` → Response. Unlink (DELETE) soft-deletes the row
and publishes `unlinked`. See §8.6.

**Search catch-up (`tasks.md` AUD-G9):** `search_sync::spawn` reads, every
`SEARCH_SYNC_INTERVAL_MS` (default `1000`; `0` turns it off), up to
`SEARCH_SYNC_BATCH_SIZE` (default `200`) changes per page in
`(change_xid, id)` order. A trigger records `change_xid`, the writing
transaction's id, in `worker_search_changes` on every `workers` write; a
write that changes only a child table without touching `workers` is not seen.
The cursor is saved in `.search_sync_watermark.json` inside
`SEARCH_INDEX_PATH` and never passes the oldest transaction running when a
pass began. A cursor ahead of the database (a restore or a new cluster) is
discarded, and ids carried over by a logical restore are re-stamped. A
replica with no cursor reads every worker. `GET /metrics.prom` reports
`worker_search_index_lag_seconds`, `worker_search_index_pending_records`,
`worker_search_index_failures_total` and
`worker_search_sync_batches_total`.

The service creates the index directory at boot when it is missing.

### 8.6 Cross-service link events

Worker originates cross-service edges (§5.4) and publishes them on the
**existing** event envelope via the existing `EventProducer` — no new
transport, no new outbox path. Two `kind` values are added alongside the
CRUD/merge events:

- `linked` — emitted on edge create/upsert. Envelope `entity` = `worker`,
  `pid` = the worker; the edge detail (`edge_id`, `from_ref`, `to_ref`,
  `edge_kind`, `role`, `confidence`, `provenance`, `valid_from`,
  `valid_to`) rides in `data`.
- `unlinked` — emitted on soft-delete; carries `{edge_id}` and the refs
  so the read-side aggregator can remove the edge.

The matching/adapter layer MUST NOT project `entity_links` into matcher
input (partition rule, §5.1). See
[cross-service linking §4.2](../../../agents/share/cross-service-linking.md).

