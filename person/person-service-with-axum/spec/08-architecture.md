## 8. Architecture

### 8.1 Module layout

```
src/
├── bin/main.rs              # binary entry: App::run(axa::cli::parse(…))
├── app.rs                   # axa App Hooks (routes, after_routes, queue)
├── api/
│   ├── mod.rs               # ok, ApiProblem (responses)
│   ├── rest/                # REST API (Axum) — 15 endpoints, mounted at /api
│   ├── fhir/                # FHIR R5 Person + bundle stubs
│   └── grpc/                # real Tonic server (T-6): mod.rs (serve + generated
│                             # proto module) + service.rs (PersonGrpcService)
├── models/                  # Person, HumanName, Identifier, …
├── db/                      # all SQL: sqlx row structs, repositories, audit, outbox, erasure
├── matching/                # algorithms + scoring + phonetic
├── relay.rs                 # durable outbox relay loop + retention purge
├── search/                  # Tantivy index + query
├── search_sync.rs           # durable per-replica PostgreSQL→Tantivy catch-up + lag metrics
├── streaming/               # EventProducer trait + InMemoryEventPublisher
├── validation/              # boundary validators + normalisers
├── privacy/                 # masking + GDPR export + consent
├── config/                  # env loading + Config struct
├── error.rs
└── lib.rs
```

The crate boots through **axa**. The binary target is
`src/bin/main.rs`, whose `main()` calls
`App::run(axa::cli::parse(…))` — axa parses the subcommands
(`start`, `db migrate`, `task`, …) and `App::run` (`src/app.rs`)
dispatches them; `db` commands run `db::MIGRATOR` (`sqlx::migrate!`)
through `axa::sqlx`. There
is no hand-rolled `Config::from_env → AppState → serve` path.

`App` (in `src/app.rs`) implements axa's `Hooks`:

- `routes()` registers the axa `Routes` — `persons_routes()` (the `/api`
  surface) and `metrics_routes()` (root `/metrics.prom`).
- `after_routes()` builds the boot-time singletons (domain `Config` via
  `Config::from_env`, the Tantivy `SearchEngine`, the
  `ProbabilisticMatcher`), constructs `AppState`, **spawns the gRPC
  server** (`crate::api::grpc::serve`, T-6) as a background task with a
  cloned `AppState` — a bind/serve failure is logged, not fatal, so the
  REST surface still boots even if `grpc_port` is unavailable — inserts
  the original `AppState` into axa's `shared_store`, and merges the
  Swagger UI onto axa's Axum router. CORS comes from
  `axa::middleware::apply`, per `CORS_ALLOWED_ORIGINS`.

`proto/person.proto` (crate root, alongside `Cargo.toml`) and `build.rs`
are the gRPC codegen inputs: `build.rs` compiles the `.proto` via
`tonic-prost-build` (tonic 0.14 split prost codegen out of `tonic-build`
into this crate; 2026-09-07) into `$OUT_DIR`, included by
`tonic::include_proto!` in `src/api/grpc/mod.rs`'s `proto` submodule —
the generated code is never checked in.

Migrations run via the axa CLI (`cargo run -- db migrate`) and are
**auto-run in development** (`auto_migrate`, per
[`README.md`](../README.md) / `config/development.yaml`); production
applies them explicitly. Integration tests drive the production router
through `App::boot_test`.

### 8.2 Layering rules

- `api/*` depends on `db`, `matching`, `search`, `streaming`,
  `validation`, `privacy`.
- `matching` and `search` MUST NOT depend on `api` or `db`
  repositories — they take values, not connections.
- `db` MUST NOT depend on `api`.
- `models` are leaves — they depend on `serde`, `chrono`, `uuid` only.

### 8.3 Trait-based abstraction

| Trait | Implementations |
|---|---|
| `PersonRepository` | `PgPersonRepository` (sqlx) |
| `PersonMatcher` | `ProbabilisticMatcher`, `DeterministicMatcher` |
| `EventProducer` | `InMemoryEventPublisher` (Fluvio planned) |
| `EventConsumer` | stub |

### 8.4 Application state

`AppState` (`src/api/rest/state.rs`) holds:
`db`, `person_repository: Arc<dyn PersonRepository>`,
`event_publisher: Arc<dyn EventProducer>`,
`audit_log: Arc<AuditLogRepository>`,
`search_engine: Arc<SearchEngine>`,
`matcher: Arc<dyn PersonMatcher>`,
`config: Arc<Config>`.

### 8.5 Data flow

**Create:** HTTP POST → Validation → Duplicate detection → Repository
INSERT and audit row → commit → Event Publish → Search Index → Response.

**Match:** HTTP POST → Search engine (blocking candidates) → Repository
GET → `Matcher::find_matches` → score + classify → Response.

**Merge:** HTTP POST → lock both, then read them → authorize → transfer data
→ update main → soft-delete duplicate → audit → commit → publish `Merged` →
update index → Response, masked for the caller.

**Multi-replica search catch-up (`SEARCH-1`):** Inline handlers update the
receiving replica's local Tantivy index synchronously (serialized via
`SearchEngine`'s writer mutex so concurrent writes never collide on
Tantivy's single-writer lock, and deleting any prior `id` term before
adding so updates are idempotent). Each replica also runs
`search_sync::spawn` (`SEARCH_SYNC_INTERVAL_MS`, default `1000` ms;
`SEARCH_SYNC_BATCH_SIZE`, rows per page, default `200`; 5-second documented
convergence SLA), tailing `persons` in `(change_xid, id)` order against a
persisted per-replica cursor (`.search_sync_watermark.json` inside
`SEARCH_INDEX_PATH`) and publishing `person_search_index_lag_seconds`,
`person_search_index_pending_records`, `person_search_index_failures_total`,
and `person_search_sync_batches_total` on `GET /metrics.prom`.

The service creates the index directory at boot when it is missing.

The index write runs on a blocking thread (`spawn_blocking`), never on the
async runtime, so a slow write cannot hold up a request waiting for a
database connection. Every engine a process opens
on one index directory shares one write lock, so they wait for each other
rather than fail with `LockBusy`; a rebuild holds it until it commits.
A request's own index write (REST, FHIR and gRPC handlers) does the same,
through `search::index_off_runtime` / `delete_off_runtime`, and the response
waits for it (AUD-M21).
So do the bulk import and the retention sweep (AUD-M26).

Catch-up MUST NOT lose a change to timing. A trigger records `change_xid`,
the writing transaction's id, in `person_search_changes` on every `persons`
write. A logical restore keeps the source cluster's ids; each pass first
re-stamps any the database has not reached, without touching `persons`. The cursor never
passes the oldest transaction still running when a pass began, so a change
that commits late is still read; rows above that point are re-read and
skipped if already applied. A pass saves the cursor after each page, and a
page is not bounded by time. A cursor ahead of the database (a restore or
new cluster) is discarded and the index re-read. A failed index write leaves
the cursor unadvanced. A long-running transaction anywhere in the cluster
holds the cursor back: it costs re-reading, never a lost change. A change to a
child table that does not also write its `persons` row is not seen.

### 8.6 Cross-service entity links (write side)

Per [cross-service linking](../../../agents/share/cross-service-linking.md),
the Person Service originates outbound cross-service edges (§5.4) without
calling the target service. The write path is **optimistic**:

**Link:** HTTP POST `/api/persons/{pid}/links` → validate edge kind +
`to_ref` → upsert into `entity_links` (§10.4) → publish `linked` event →
Response. No cross-service call.

**Unlink:** HTTP DELETE `/api/persons/{pid}/links/{id}` → soft-delete
the row (`deleted_at`) → publish `unlinked` event → Response.

The `linked` / `unlinked` events are two new `kind` values on the
**existing** event envelope and reuse the same `EventProducer` /
outbox path — no new transport
([cross-service linking §4.2](../../../agents/share/cross-service-linking.md)).
The envelope's `entity`/`pid` are the **from** (person) side; the edge
detail (`edge_id`, `from_ref`, `to_ref`, `edge_kind`, `role`,
`confidence`, `provenance`, `valid_from`/`valid_to`) rides in `data`.

The matching adapter (`src/matching/adapter.rs`) MUST NOT read
`entity_links` — cross-service links are never a match signal (the
partition rule, §5.1; [cross-service linking §7](../../../agents/share/cross-service-linking.md)).

