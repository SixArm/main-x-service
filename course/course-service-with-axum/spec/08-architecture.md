## 8. Architecture

The service is a [axa](https://axa) application (axa on
Axum 0.8). axa owns the lifecycle — CLI, environment config,
database connection, migrations, background queue — and the REST
surface is registered as native axa controllers. This crate is the
family's reference for the idiomatic-controller shape.

### 8.1 Module layout

```
src/
├── bin/main.rs              # binary entry — axa CLI: cli::main::<App, Migrator>()
├── app.rs                   # `App` functions impl (boot, routes, after_routes)
├── api/
│   ├── mod.rs               # ok, ApiProblem
│   └── rest/                # controllers: handlers + courses_routes() + ApiDoc + AppState
│                             #   + auth.rs (T-15) + fhir.rs (T-20 controller)
├── models/                  # Course, CourseInstance, Provider, identifier, …
├── db/                      # all SQL (sqlx query! literals): row structs + repository + audit + outbox (T-21, T-31)
├── matching/                # service-side adapter onto course_matcher::MatchingEngine
├── search/                  # Tantivy index + query
├── validation/               # FR-21..FR-28 + input-size caps (SEC-M1, T-5)
├── privacy/                  # mask_course + GDPR Article-15 export (T-10)
├── streaming/                 # in-memory EventPublisher (T-9) + durable-outbox Envelope (T-21)
├── fhir/                      # non-standard Basic resource structs + conversions (T-20)
├── compliance/                 # record/audit-log integrity digests + MAC (§2.1c, T-24)
├── relay.rs                    # outbox relay + retention + FluvioSink (T-22/T-23)
├── config/                  # domain Config (search / matching / streaming knobs)
└── error.rs
config/                      # axa environment config (development / test / production YAML)
migrations/                  # hand-written SQL <version>_<name>.up.sql / .down.sql, run by sqlx::migrate!
.sqlx/                       # committed query! check data (build with SQLX_OFFLINE=true)
```

### 8.2 Boot sequence

`cargo run -- start` (or `cargo run -- start`) → axa CLI →
`App::run` (auto-migrating through `db::MIGRATOR`, T-31) loads
`config/<environment>.yaml` — server port `8084` / binding in
development, PostgreSQL `database` + Postgres-backed `queue`,
`auto_migrate: true` — then:

1. `App::routes` registers axa's default routes (`/_health/live`, `/_health/ready`, `/_health/startup`) plus `courses_routes()`, an axa `Routes` table with
   prefix `/api`.
2. `App::after_routes` builds the boot-time singletons — domain
   `Config::from_env` → `SearchEngine::new` → `CourseMatcher::new` →
   `AppState::new` — places `AppState` in the `AppContext` shared
   store, and merges Swagger UI (`/swagger-ui`,
   `/api-docs/openapi.json`) onto the router. CORS comes from
   `axa::middleware::apply`, per `CORS_ALLOWED_ORIGINS`.

Handlers keep their `State<AppState>` signatures; a
`FromRef<AppContext>` impl on `AppState` (in `src/api/rest/state.rs`)
retrieves the state from the shared store, so the same handlers run
as native axa controllers. Tests drive this same router through
`App::boot_test`.

This boot shape mirrors the
[authentication-service](../../../authentication/authentication-service-with-axum/),
the family's first axa crate.

### 8.3 Layering rules

1. `models/` MAY NOT depend on `db/`, `api/`, `search/`.
2. `api/` MAY depend on every other module; nothing depends on
   `api/` except `app.rs` (which wires it into axa).
3. `matching/` is a thin adapter over the canonical
   [`course-matcher`](../../course-matcher-rust-crate/) crate.
4. `search/` MAY depend on `models/` only.

### 8.4 Data flow

**Create:** HTTP POST → validate → duplicate-detection (search +
matcher) → on duplicate return `409 MatchResult[]`; on success
repository INSERT → search index → audit log → event publish →
response.

**Match:** HTTP POST → blocker (`search_by_name_and_provider`) →
load candidates → `CourseMatcher::find_matches` → renormalised
weighted score → response.

**Merge:** HTTP POST → in one transaction: lock both → read both → move
instances / syllabus → fold identifiers / links into main → update main →
soft-delete duplicate → record the merge → after commit: update index → audit log + `CourseMerged` event → response.

**Search catch-up (`tasks.md` AUD-G9):** `search_sync::spawn` reads, every
`SEARCH_SYNC_INTERVAL_MS` (default `1000`; `0` turns it off), up to
`SEARCH_SYNC_BATCH_SIZE` (default `200`) changes per page in
`(change_xid, id)` order. A trigger records `change_xid`, the writing
transaction's id, in `course_search_changes` on every `courses` write; a
write that changes only a child table without touching `courses` is not seen.
The cursor is saved in `.search_sync_watermark.json` inside
`SEARCH_INDEX_PATH` and never passes the oldest transaction running when a
pass began. A cursor ahead of the database (a restore or a new cluster) is
discarded, and ids carried over by a logical restore are re-stamped. A
replica with no cursor reads every course. `GET /metrics.prom` reports
`course_search_index_lag_seconds`, `course_search_index_pending_records`,
`course_search_index_failures_total` and `course_search_sync_batches_total`.
