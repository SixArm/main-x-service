# Course Service

A high-performance, enterprise-grade Course Service system built with Rust.

A registry of **course identities** based on
[schema.org/Course](https://schema.org/Course). The Course Service is
the abstract template (CS101 — Introduction to Computer Science);
its `CourseInstance` sub-resource is the specific offering (CS101,
Fall 2026, Prof. Smith, in-person). One course → many instances.

Sits between the [Thing Service](../../thing/thing-service-with-axum/)
(anything with an identity) and the
[Event Service](../../event/event-service-with-axum/) (occurrences with
locations and parties).

> **Status.** Production-ready MVP. FR-1..FR-9 (CRUD / search /
> match / merge / dedup) + FR-10..FR-13 (instance sub-resource) +
> FR-14..FR-18 (audit / streaming / privacy) are all wired, plus the
> family-wide auth guard (T-15): offline PASETO v4.public bearer
> verification + ABAC blanket enforcement on `/api/*` and `/fhir/*`,
> **default-off** via `COURSE_REQUIRE_AUTH` (see
> [`agents/share/authentication-sessions.md`](../../agents/share/authentication-sessions.md)).
> Also shipped: the durable transactional-outbox event bus with an
> opt-in real-broker Fluvio sink (T-21..T-23), a deliberately
> **non-standard FHIR** surface at `/fhir/Basic` (T-20, since no FHIR
> R5 resource models a course), header-based `Accepts-version` API
> negotiation (T-25), and default-off row-level integrity digests +
> audit-log MAC verification (T-24). Not built: gRPC (not even a
> stub), OpenTelemetry export, and bulk import/export (T-19, designed
> not built). See [`spec.md §13`](spec/13-tasks.md) for the per-task
> ledger.

## Quick start

### Option 1: Podman compose (recommended)

```bash
# From the repo root because the Dockerfile pulls in the sibling
# course-matcher crate via the path dependency.
cd course/course-service-with-axum
cp .env.example .env

# Brings up postgres + course-service.
podman compose up -d

# Wait for healthy:
podman compose logs -f course-service

# Service on host port 8084 (avoids clashing with person-service on 8080).
curl http://localhost:8084/api/health
```

### Option 2: native build

```bash
# Prerequisites: Rust 1.98+ (2024 edition), PostgreSQL 18+, podman (optional).
cp .env.example .env

# Set up the database.
podman run -d --name course-postgres -p 5434:5432 \
  -e POSTGRES_DB=course \
  -e POSTGRES_USER=course_user \
  -e POSTGRES_PASSWORD=course_password \
  postgres:18-alpine

# Build and run (axa): point DB_URL at the database, then
# start. Migrations run automatically in development (config auto_migrate).
export DB_URL=postgres://course_user:course_password@localhost:5434/course
cargo run -- start            # or: cargo run -- start

# Migrations can also be run explicitly:
cargo run -- db migrate
```

### Database

Persistence is sqlx with no ORM; every statement is a `query!` literal
in `src/db/`, and spec §10 has the rules. The macros check queries
against the committed `.sqlx/` data, so build with `SQLX_OFFLINE=true`
(CI does) unless `DB_URL` points at a **migrated** database: with
it set and the schema missing, the build fails with "relation does not
exist".

```bash
cargo run -- db migrate             # apply migrations/*.up.sql
cargo run -- db status              # each migration, applied or pending
AXA_DESTROY_DATA=true cargo run -- db down 1   # development / test only
AXA_DESTROY_DATA=true cargo run -- db reset    # drop everything, migrate

# After changing a query or a migration, regenerate .sqlx/ against a
# migrated database, and commit it:
SQLX_OFFLINE=false cargo sqlx prepare -- --all-targets
```

## API

REST routes mount under `/api/courses/*` and `/api/courses/{id}/instances/*`.
See [`agents/restful.md`](agents/restful.md) for the full list. All
endpoints return bare JSON on success and an RFC 9457 problem
(`application/problem+json`) on failure (`spec/restful` §1.3).
URLs are version-free; negotiate the response shape with the
`Accepts-version` header (default `1.0`) per
[`agents/share/api-versioning.md`](../../agents/share/api-versioning.md).

A separate, deliberately **non-standard FHIR** surface is served at
`/fhir/Basic{,/{id}}` + `/fhir/metadata` — no FHIR R5 resource models
an educational course, so a course is wrapped as a FHIR `Basic`
resource rather than left unimplemented (see
[`agents/share/fhir.md`](../../agents/share/fhir.md) §3 and
`agents/restful.md`).

Interactive OpenAPI 3 documentation ships with the binary:

- Swagger UI: `http://localhost:8084/swagger-ui`
- Raw spec: `http://localhost:8084/api-docs/openapi.json`

Prometheus metrics are served at the application root:

- `GET /metrics.prom` — text-exposition format (`text/plain; version=0.0.4`), public (no bearer token). Counters: `course_created_total`, `course_updated_total`, `course_deleted_total`, `course_merged_total`, plus a labelled `http_requests_total{path,status}`. Configure your scraper with `metrics_path: /metrics.prom`.

The Event Service uses `/api/`; Course does NOT — direct `/api`.

### Worked example — duplicate on create (409, FR-1 / FR-20)

`POST /api/courses` blocks against existing records before inserting.
A deterministic short-circuit (e.g. a shared `provider_id` +
`course_code`, or a matching DOI / Wikidata / `same_as` URL) pins the
score and the create is rejected with `409 Conflict`; the ranked
candidates ride under the problem's `errors` as a `ScoredCandidate[]`:

```bash
curl -s -X POST http://localhost:8084/api/courses \
  -H 'content-type: application/json' \
  -d '{"name":"Introduction to Computer Science","course_code":"CS101","provider_id":"3f1a…"}'
```

```jsonc
// HTTP/1.1 409 Conflict
// Content-Type: application/problem+json
{
  "type": "about:blank",
  "title": "Conflict",
  "status": 409,
  "detail": "A probable duplicate already exists; see `errors` for ranked candidates.",
  "code": "duplicate_candidate",
  "errors": [
    {
      "course_id": "9c2b…",          // existing record this clashes with
      "name": "Intro to Computer Science",
      "course_code": "CS101",
      "score": 1.0,                   // deterministic short-circuit
      "quality": "certain"
    }
  ]
}
```

Re-POST with a distinct `course_code` (or call
`POST /api/courses/check-duplicates` first to preview the candidates
without writing).

### Worked example — scrape metrics (T-16)

```bash
curl -s http://localhost:8084/metrics.prom
```

```text
# HELP course_created_total Total course records created.
# TYPE course_created_total counter
course_created_total 12
# HELP course_merged_total Total course merges performed.
# TYPE course_merged_total counter
course_merged_total 3
```

The labelled `http_requests_total{path,status}` family is observed on
every request by a `route_layer` middleware (T-18), labelled by the
matched route template (e.g. `/api/courses/{id}`, not the concrete id).
It emits no sample line until the first request is served.

## Configuration

Server binding, logger, database pool, and the background queue are
owned by the axa environment config in `config/<environment>.yaml`
(development binds `localhost:8084`; `DB_URL` is interpolated
into the `database` and `queue` blocks). Domain knobs still come
from the environment via `Config::from_env`:

| Variable                   | Description                | Default                 |
| -------------------------- | -------------------------- | ----------------------- |
| `DB_URL`             | Postgres connection string | —                       |
| `SEARCH_INDEX_PATH`        | Tantivy index directory    | `./data/search_index`   |
| `MATCHING_THRESHOLD`       | Probabilistic match cutoff | `0.85`                  |
| `SEARCH_CACHE_SIZE_MB` | Tantivy cache budget in MB | `512` |
| `SEARCH_SYNC_INTERVAL_MS` | Search catch-up interval (0 = off) | `1000` |
| `SEARCH_SYNC_BATCH_SIZE` | Catch-up rows per page | `200` |
| `RUST_LOG`                 | tracing-subscriber filter  | `info`                  |
| `OTLP_SERVICE_NAME` | service.name sent to the collector | `course-service` |
| `OTLP_ENDPOINT` | OTLP collector endpoint; unset means export is off | (off) |
| `OTLP_ALLOW_INSECURE` | Allow plain `http` to a remote collector | off |

**Parsed but not read anywhere else** (legacy `Config` fields
that nothing in `src/` consults — the real bind address/port come from
axa's own `config/<environment>.yaml`, and there is no streaming-broker
client in this crate): `GRPC_PORT` (no gRPC surface exists at all — not
even a stub), `STREAMING_BROKER_URL`
/ `STREAMING_TOPIC` (superseded by the real durable-bus config below).
Flagged rather than silently dropped in case a future pass wires or
removes them.

The **real** event-bus / auth / compliance environment variables are
not `Config::from_env` fields — they're read directly where used, and
are documented at their task entries in
[`spec/13-tasks.md`](spec/13-tasks.md) and `CHANGELOG.md` rather than
duplicated here: `COURSE_EVENT_TRANSPORT`, `COURSE_EVENT_RELAY[_INTERVAL_SECS]`,
`COURSE_EVENT_RETENTION_DAYS`, `COURSE_FLUVIO_ENDPOINT`, `COURSE_EVENT_TOPIC`
(T-21/T-22/T-23); `COURSE_REQUIRE_AUTH`, `COURSE_PASETO_KEYS[_URL]`,
`COURSE_PASETO_KEYS_REFRESH_SECS`, `COURSE_ABAC_POLICY[_FILE]` (T-15, AU-2);
`COURSE_KEYCLOAK_URL` / `_REALM` / `_AUDIENCES` / `_ROLE_MAP[_FILE]` /
`_REQUIRE_VERIFIED_EMAIL` (optional `keycloak` feature, KC-1);
`COURSE_INTEGRITY_MAC_KEY[_FILE|_ID]`, `COURSE_INTEGRITY_MAC_KEYS_RETIRED`
(T-24).

## Testing

```bash
# 123 unit tests + 2 DB-gated #[ignore] (matcher facade, search index,
# validation, db helpers, streaming/outbox, privacy, compliance/integrity,
# config, relay, fhir, metrics, router + handlers + auth + versioning);
# run for the live count.
cargo test --lib

# 14 bridge tests pinning the service ↔ canonical course-matcher
# contract (identical clones, deterministic short-circuits, per-enum
# routing, config presets).
cargo test --test duplicate_detection

# 12 DB-backed integration tests. Skipped by default — opt in with
# `--ignored` after the Postgres bring-up below.
DB_URL=postgres://course_user:course_password@localhost:5434/course \
  cargo test --test api_integration_test -- --ignored

# Three criterion benches (matching, search, validation).
cargo bench
```

See [`agents/testing.md`](agents/testing.md) for the layout and
[`docker-compose.yml`](docker-compose.yml) for the dev Postgres
bring-up the integration suite expects to be migrated against.

## Compliance

- **GDPR**: right of access via `GET /api/courses/{id}/export`;
  right to erasure via soft-delete + `/masked` view.
- **FERPA**: masked view conceals instructor / student identifiers
  on `CourseInstance` records; audit log preserves access trail.

## Status

- **Persistence**: sqlx, no ORM — every statement a `query!` literal in
  `src/db/`, transactional repository CRUD (T-3, T-31); CourseInstance
  sub-resource (T-8); merge bookkeeping.
- **Search**: Tantivy `SearchEngine` with exact / fuzzy / blocking
  queries; reader reload after every commit (T-4).
- **Matching**: canonical [`course-matcher`](../course-matcher-rust-crate/)
  driven through the service-side adapter (T-6); 14 bridge tests
  pin the contract (T-11).
- **Validation**: FR-21..FR-28 with nested-instance path prefixes
  (T-5).
- **REST**: FR-1..FR-9 + FR-14..FR-18 wired (T-7 / T-8 / T-9 / T-10);
  OpenAPI via utoipa (T-14).
- **Audit + streaming**: `AuditLogRepository` + in-memory
  `EventPublisher` MVP (T-9), plus the durable transactional-outbox bus
  (`course_outbox` table, T-21) and its Phase-3 relay + retention
  (T-22) with a real-broker `FluvioSink` behind the `fluvio` cargo
  feature (T-23, off by default).
- **Privacy**: `mask_course` + GDPR Article-15 export (T-10).
- **FHIR**: deliberately non-standard `/fhir/Basic` surface (T-20) — no
  FHIR R5 resource models a course.
- **Row-level integrity**: `GET /api/records/verify` + `GET
  /api/audit/verify` (T-24) — SHA-256 + SHA3-256 digests and a keyed
  HMAC-SHA256 MAC, default off. No hash chain (unlike person / worker /
  care-pathway / case).
- **API versioning**: `Accepts-version` header negotiation (T-25),
  `/api/*` only.
- **Metrics**: Prometheus `GET /metrics.prom` (T-16) — process-wide
  registry, CRUD/merge counters, labelled `http_requests_total`
  observed on the live request path (T-18).
- **Tests**: 123 unit + 2 DB-gated #[ignore] unit + 14 bridge + 12
  #[ignore]-tagged integration (T-12) + 1 #[ignore] auth-activation +
  1 feature-gated #[ignore] Fluvio round-trip + 3 criterion benches
  (T-13).
- **Auth**: offline PASETO v4.public bearer verification + ABAC blanket
  guard on `/api/*` and `/fhir/*` (T-15), **default-off** via
  `COURSE_REQUIRE_AUTH`, with key rotation + policy hot-reload without
  a restart (AU-2); `GET /api/whoami` echoes verified claims. See
  [`agents/share/authentication-sessions.md`](../../agents/share/authentication-sessions.md).
- **gRPC**: not built — no `tonic`/`prost` dependency, not even a stub.
- **OpenTelemetry export**: not built — structured `tracing` only.
- **Bulk import / export**: designed (spec §9.2) but not built (T-19).

## License

Dual-licensed under MIT OR Apache-2.0 OR BSD-3-Clause OR GPL-2.0-only
OR GPL-3.0-only OR OGL-UK-3.0 OR CC-BY-NC-SA-4.0.
