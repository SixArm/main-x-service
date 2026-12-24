# AGENTS.md — Organization Service

Entry point for AI coding agents working in the `organization-service`
crate: a registry of **organization identities**
([schema.org/Organization](https://schema.org/Organization)).

## Specification Driven Development

**The `spec/` directory is the source of truth.** 
- Before doing anything read all files inside the `spec/` directory using your file-reading tools.
- Treat all files inside `spec/` as strict requirements. Where any file disagrees with the spec, the spec wins: fix the file, or change the spec on purpose and bring the other files into line in the same commit. 
- Do not improvise structure, style, or citation practice.

## What this is

A **axa** service for organization records: CRUD + matching,
embedding the canonical [`organization-matcher`](../organization-matcher-rust-crate).
Notably, the API DTO **is** `organization_matcher::Organization` — the
service stores it verbatim (JSONB) and matches with the same type, so
there is no separate model or adapter to drift.

| Question | Answer |
|---|---|
| Framework | axa (`AppContext`/CLI, axa config, axa's `sqlx` feature: `ctx.db` is a `sqlx::PgPool`). |
| Build / test | `cargo build` · `cargo test` (DB-free) · `cargo test -- --ignored` (request-level suite; needs Postgres). |
| Run | `cargo run -- start` (needs Postgres). |
| Persistence | sqlx, no ORM. One `organizations` table: `pid`, `name`, `data` (JSONB Organization), `active`, soft-delete. **All SQL is in `src/models/`** as `query!` literals checked against the committed `.sqlx/`. |

## API surface

API URLs are version-free; select the version with the `Accepts-version` header (default `1.0`) — see [`agents/share/api-versioning.md`](../../agents/share/api-versioning.md).

| Method | Path | Purpose |
|---|---|---|
| POST | `/api/organizations` | Create (body: `Organization`) → `{pid, name}`; real-time duplicate check (ORG-T3) — `409` with candidate matches on a likely duplicate |
| GET | `/api/organizations?limit=&cursor=` | List active, paged by signed cursor (`Link: rel="next"` while more follow, no total; default first 100, a `limit` above 500 or a bad cursor is `422`) |
| GET | `/api/organizations/search?q=[&fuzzy][&phonetic]` | Tantivy full-text search (name, legal name, alternate names, identifiers, keywords, address, url); `fuzzy` = typo-tolerant, `phonetic` = Soundex |
| GET | `/api/organizations/{pid}` | Fetch the stored `Organization` (record-level ABAC; a `mask`-obligation allow returns the redacted view) |
| GET | `/api/organizations/{pid}/masked` | The masked view: telephone / email / street line / fiscal identifiers redacted |
| GET | `/api/organizations/{pid}/export` | GDPR right-of-access export (audited; masked when the policy says so) |
| PUT | `/api/organizations/{pid}` | Replace payload |
| DELETE | `/api/organizations/{pid}` | Soft-delete |
| POST | `/api/organizations/match` | Rank a `{query, candidates}` set (no persistence) |
| POST | `/api/organizations/check-duplicates` | Match a query against stored orgs |
| POST | `/api/organizations/deduplicate` | Batch-scan stored orgs pairwise; persist candidates in the stored review queue |
| GET | `/api/organizations/review-queue` | Stored review queue (filter `status`, `limit`) |
| POST | `/api/organizations/review-queue/{id}/decision` | Decide a pending review item (`confirmed` / `rejected`) |
| POST | `/api/organizations/merge` | Merge a duplicate into a survivor (`422` equal pids, `404` unknown) |
| GET | `/api/organizations/merges/recent` | Merge-history records |
| POST | `/api/organizations/import` | BLK-5: multipart JSONL/CSV/TSV upload → `202 {job_id}` |
| GET | `/api/organizations/import/{id}` | BLK-5: import job status + counts + `errors_url` |
| POST | `/api/organizations/export` | BLK-5: `{format, q, limit, offset, masking_profile, include_soft_deleted}` → `202 {job_id}` |
| GET | `/api/organizations/export/{id}` | BLK-5: export job status + `download_url` |
| GET | `/api/organizations/bulk-jobs` | BLK-5: recent bulk jobs, newest first; the caller's own unless record-free `destructive` (spec §10.7) |
| GET | `/api/organizations/whoami` | Verified bearer-token claims (`401` without one) |
| GET | `/api/organizations/audit/recent` · `/{pid}/audit` | Audit trail |
| GET | `/api/organizations/events/recent` | In-memory event stream (frozen `EventView {kind,pid,name,seq}` projection of the canonical `Envelope`) |
| GET | `/swagger-ui` · `/api-docs/openapi.json` | API docs |
| GET | `/metrics.prom` | Prometheus metrics (text-exposition; root path, public) |

Plus axa's default `/_health/live`, `/_health/ready`, `/_health/startup`.

**FHIR R5 — family reference implementation.** `GET`/`POST`/`PUT`/`DELETE
/fhir/Organization{,/{id}}`, `GET /fhir/Organization?<params>` (a
searchset `Bundle`; `_id`, `_lastUpdated`, `_count`, `identifier`,
`name`, `address`, `address-city`, `address-postalcode`), and `GET
/fhir/metadata` (the `CapabilityStatement`) — see
[`agents/share/fhir.md`](../../agents/share/fhir.md). `src/fhir/` maps
the stored `organization_matcher::Organization` to a FHIR
`Organization` (`high` fidelity); every non-2xx response is an
`OperationOutcome`; these routes sit behind the same auth+ABAC guard as
`/api/*`. Organization was built first here and is the copy source for
the other in-scope services.

## Scope

CRUD (paged list/search — `?limit=&cursor=`, `Link: rel="next"`,
no total) + matching + **name search** + **record merge** +
a stored **review queue** + **audit log** + **event streaming**
(in-memory + a durable transactional outbox, both default-off transport
selectable) + **OpenAPI/Swagger** + **Prometheus metrics**
(`/metrics.prom`) + **offline PASETO v4.public verification**
(`AuthUser`/`MaybeAuthUser`, `/whoami`, audit/merge `actor`) + **ABAC
policy authorization** inside the blanket guard + a **FHIR R5 API**
(family reference implementation, above) + **header-based API
versioning** (`Accepts-version`, above) + **request-level tests**
(Postgres, `#[ignore]`-gated) are wired. The wire format is snake_case
(`legal_name`, `same_as`, …) and validation failures return `422`.
Blanket `/api/*` (and `/fhir/*`) auth enforcement is implemented
(`auth::enforce`, default-off via `ORGANIZATION_REQUIRE_AUTH`).
**Tantivy full-text search** (`src/search/`) replaced the Postgres
`ILIKE` name search: fuzzy + phonetic retrieval, and `check-duplicates`
blocks on the index rather than scanning. The index is derived — every
hit is resolved against Postgres — and rebuildable via
`cargo run -- task search_reindex` (plus an automatic boot rebuild when it
is empty and the table is not). **Privacy** (`src/privacy.rs`) provides
field masking, the masked view, and the audited GDPR export, wired to
the ABAC `mask` obligation; there is deliberately **no consent model**
(an organization is not a data subject — the person service owns the
consent of the people behind it). Still deferred (spec §13): richer
validation beyond identifier check-digits (URL/country-code format),
real-time duplicate check on create, and moving the structured FHIR
search onto the index. The published-Ed25519-key set is fetched over
HTTP at boot when `ORGANIZATION_PASETO_KEYS_URL` is set (fetched set
wins; warn + env fallback via `ORGANIZATION_PASETO_KEYS` otherwise —
the service always boots) and **refreshed periodically thereafter**
(`ORGANIZATION_PASETO_KEYS_REFRESH_SECS`, default hourly; AU-2); the
ABAC policy file is likewise watched and hot-reloaded without a
restart. For a quick demo dataset,
`cargo run -- task seed_examples` loads the repository's shared fixture
(`examples/data/organizations.jsonl`, 20 rows) via the model-layer
create (no duplicate check, no audit row, no event — deliberate for a
seed task); it refuses to insert into a non-empty table (EX-4).

**BLK-5 async bulk import/export** (`src/bulk/`) is implemented, scoped
to **JSONL + CSV + TSV** (no Parquet; TSV lands 2026-08-21, sharing the
CSV codec via a declared delimiter — never sniffed) and a
**local-filesystem-only**
artifact store (no S3 backend — the trait is async so a future S3
backend needs no signature change). Stable key: LEI → DUNS → explicit
`pid` (`src/bulk/stable_key.rs`); a keyless row runs the same
search-blocking + matcher duplicate detection `check-duplicates` uses
and is queued in the review queue with `provenance = "import"` (the
`review_queue` table gained a `provenance` column,
`migrations/2026080300000001_review_queue_provenance`). Every written row goes through
`streaming::create_and_emit`/`update_and_emit`, so a bulk-imported
organization gets the same event/audit/search-index side effects as one
created interactively. The per-row upsert takes a SEC-B3 stable-key
advisory lock on its own transaction and writes through
`streaming::create_on`/`update_on` on that transaction, so two
importers racing one stable key leave one row (spec §10.7
"Concurrency").

**Durable event bus Phase 3** (`src/relay.rs`) is implemented: a
background relay drains the `event_outbox` table to an `EventSink`,
gated by `ORGANIZATION_EVENT_TRANSPORT=outbox` **and**
`ORGANIZATION_EVENT_RELAY` (both default-off, so it is a no-op by
default). The default sink is a no-broker `LoggingSink`; **`FluvioSink`**
(BUS-3, ported from case-service's BUS-1 reference) is the real-broker
sink, behind this crate's own `fluvio` Cargo feature (off by default).
`ORGANIZATION_FLUVIO_ENDPOINT` selects it over `LoggingSink`; set
without the `fluvio` feature compiled in, the relay refuses to start
(logged at `error`) rather than silently falling back —
`compose.fluvio.yaml` + `ci/fluvio/` provision a local broker
for opt-in manual runs (not part of any automated CI stage).

Auth pivot done in this crate: the family moved from RS256 JWT + JWKS to
cookie sessions + short-lived PASETO v4.public verified offline against a
published Ed25519 key (RS256/JWKS decommissioned); the `*_REQUIRE_AUTH`
flag and enforcement semantics are unchanged, only the credential
changed. See
[agents/share/authentication-sessions.md](../../agents/share/authentication-sessions.md)
(source of truth); `src/auth.rs` verifies PASETO via the
`authentication-verifier` crate (0.9, `from_paseto_keys_*`).

## Golden rules

1. **Spec-first.** Update `spec/index.md` with behavioural changes.
2. **Controller-style.** Endpoints are axa controllers in `app.rs`; new
   tables are plain-SQL `migrations/<version>_<name>.up.sql` /
   `.down.sql` pairs run by `sqlx::migrate!`.
3. **All SQL in `src/models/`.** Every statement is a `sqlx::query!` /
   `query_as!` / `query_scalar!` literal; never `QueryBuilder`,
   `raw_sql` or `AssertSqlSafe` (the clippy stage refuses them outside
   `ci/sql-allowlist.txt`). After changing a query or a migration, run
   `cargo sqlx prepare -- --all-targets` against a migrated database and
   commit `.sqlx/`; every build is `SQLX_OFFLINE=true`. A helper that
   writes takes an `axa::sqlx::Db`, so it can join a caller's
   transaction (pass `&mut *txn`); audit and outbox rows must commit in
   the same transaction as the change they describe.
4. **Reuse the matcher type.** Do not fork an `Organization` DTO — the
   service uses `organization_matcher::Organization` directly.
5. **Auth** comes from the central
   [authentication-service](../../authentication/authentication-service-with-axum) (not
   embedded here): cookie sessions + offline PASETO v4.public verification.

## Layout

```
src/
├── app.rs                 `App` functions (routes, truncate)
├── bin/main.rs            axa CLI entrypoint
├── auth.rs                 offline PASETO v4.public verify + ABAC; AU-2's
│                           `ReloadableVerifier`/`ReloadablePolicy`,
│                           `spawn_key_refresh`, `spawn_policy_watcher`
├── controllers/organizations.rs   CRUD + match + check-duplicates + search
├── controllers/fhir.rs     mounted FHIR R5 surface (`/fhir/Organization`,
│                           `/fhir/metadata`) — family reference implementation
├── fhir/                   FHIR resource structs, to/from-FHIR conversions,
│                           `OperationOutcome`, searchset `Bundle`, search-param parsing
├── privacy.rs             masking + the GDPR export envelope
├── compliance/             row-level integrity: content_hash (SHA-256),
│                           content_hash_sha3 (SHA3-256), content_mac
│                           (HMAC-SHA256, keyed) over organizations +
│                           audit_logs rows (mod.rs, record_integrity.rs,
│                           audit_integrity.rs, mac.rs); default-off
│                           without `ORGANIZATION_INTEGRITY_MAC_KEY`
├── search/                Tantivy index (index.rs schema, mod.rs engine)
├── tasks/search.rs        `search_reindex` + boot self-heal
├── tasks/seed_examples.rs `seed_examples` — loads the repo's demo
│                           fixture (examples/data/organizations.jsonl)
│                           for the tutorials (EX-4)
├── controllers/metrics.rs  GET /metrics.prom (root, public)
├── metrics.rs              process-wide Prometheus registry (OnceLock)
├── relay.rs                durable event bus Phase 3: EventSink seam,
│                           LoggingSink (default), FluvioSink (BUS-3,
│                           behind the `fluvio` Cargo feature), drain +
│                           retention loop
├── bulk/                   BLK-5 async bulk import/export (JSONL + CSV +
│                           TSV — TSV shares the csv codec via a declared
│                           delimiter; columns, csv, jsonl, stable_key,
│                           error_report, pipeline, store, worker, handlers)
├── models/                every SQL statement the service runs (sqlx
│   │                       `query!` literals) + `MIGRATOR` + `ModelError`
│   ├── organizations.rs   row struct + CRUD over the stored payload
│   ├── audit_logs.rs      audit trail (digests + MAC stamped on insert)
│   ├── merge_records.rs   merge history
│   ├── event_outbox.rs    outbox insert, relay poll/ack/purge
│   ├── bulk_jobs.rs       BLK-5 job CRUD/status helpers + lost-job update
│   └── review_queue.rs    batch-dedup review queue (now carries `provenance`)
migrations/               plain SQL, `<version>_<name>.up.sql`/`.down.sql`:
                          2022010100000001_organizations, …02_audit_logs,
                          …03_merge_records, …04_event_outbox,
                          2026071900000001_review_queue,
                          2026072800000001_integrity_digests,
                          2026080300000001_review_queue_provenance,
                          2026080300000002_bulk_jobs
.sqlx/                    offline query data for the `query!` macros
                          (regenerate with `cargo sqlx prepare -- --all-targets`)
tests/fluvio_relay.rs     `#![cfg(feature = "fluvio")]`-gated, `#[ignore]`d
                          live-broker relay round-trip (BUS-3)
tests/enforcement.rs      AU-2 activation proof: blanket guard + ABAC over
                          the real router (own binary — process-wide OnceLocks)
tests/masking.rs          privacy layer end to end: `mask` obligation on
                          GET, the masked view, the audited export (own binary)
tests/outbox_audit.rs     under `outbox` transport: entity + event_outbox +
                          audit_logs commit in one transaction (own binary)
tests/seed_examples_db.rs seed_examples (EX-4): first run seeds 20 rows,
                          second run is a no-op
tests/requests/bulk.rs    BLK-5 request-level suite (Postgres-gated)
config/                   development/production/test yaml
```

## OpenTelemetry OTLP export

Export comes from `axa::opentelemetry`, axa's `opentelemetry` feature, since
2026-11-07. The crate's own `src/observability.rs`, a port of
course-service's, is gone. `App::init_logger` starts it and installs axa's
logger with its layers, `App::with_telemetry` layers its middleware (the
`http.server.request.duration` metric and a `traceparent` response header)
inside axa's standard stack, outermost of the service's own layers in
`App::after_routes`, this crate's only router-construction surface, so a
`401` or `403` is measured, and `App::on_shutdown` sends what is queued.
Spans are axa's per-request `http-request` span and whatever the code opens
inside it.

| Variable | Meaning |
|---|---|
| `OTLP_ENDPOINT` | Collector URL. **Unset or blank means export is off**, where the old module exported to `http://localhost:4317` by default |
| `OTLP_SERVICE_NAME` | Replaces `organization-service` |
| `OTLP_ALLOW_INSECURE` | `true` allows plain `http` to a host other than this one. Without it such an endpoint stops the service at boot, because spans carry what the logs do |

The variables are deliberately unprefixed, unlike `ORGANIZATION_*`.

`tests/otlp_export.rs`, with the in-process collector in
`tests/otlp_collector/`, proves the wiring in a normal `cargo test`: a
request through `App::with_telemetry` and `axa::middleware::apply` reaches
the collector as a span and a metric, and its `traceparent` names the
exported trace. axa tests its own pipeline. None of this needs a database.

## Container image

`Dockerfile` (multi-stage, Debian 13 slim runtime) builds this crate's
production image. **Build context must be the repository root**, not
this directory — this crate's sibling path dependencies
(`integrity-mac`, `authentication-verifier`, `organization-matcher`)
live outside `organization/organization-service-with-axum/`:

```sh
podman build -f organization/organization-service-with-axum/Dockerfile \
  -t organization-service .   # run from the repository root
```

Verified end-to-end (2026-08-03): builds clean, boots against a real
Postgres, and `GET /_health/live` returns `200`. This exercise found and
fixed a real bug: `config/production.yaml`'s `mailer.smtp.auth.user`/
`password` used an unquoted Tera `{{ get_env(name="…", default="") }}`
call, which renders as YAML `null` (not `""`) when the env var is
unset — axa's `SmtpAuth` fields are `String`, not `Option<String>`, so
this failed config parsing at boot with "invalid type: unit value,
expected a string". The fix is quoting the Tera output. This crate's
`.gitignore` also excluded `config/production.yaml` entirely (an axa
scaffold default nobody had removed), which is why the bug had never
been caught — the file never left this machine, so no other checkout
could exercise it. Both are fixed (the file is now tracked; see the
`.gitignore` for the reasoning). See `.containerignore` at the
repository root (excludes every crate's `target/`, or the build context
would try to copy hundreds of GB of build artifacts). The wired
multi-service `examples/compose/` stacks (DEP-1) that build on this are
not yet written.

**Re-verified 2026-09-07** for
[`agents/share/runbooks/first-deployment.md`](../../agents/share/runbooks/first-deployment.md)'s
T-28o exercise (run against project-portfolio-management-service, then
rolled here), which found two more real defects the 2026-08-03 pass had
not: (2) the same dead axa JWT `auth:` block as portfolio's — a
`JWT_SECRET` env-var lookup with no `default` crashed a fresh container
with the var unset, for a value this crate reads nowhere (`axa` is
built without the `auth` feature; PASETO, never JWT). axa's
`Config.auth` is `Option<Auth>`, so the fix is deleting the block, not
defaulting it. (3) The Dockerfile never `COPY`'d `benches/` either,
the same gap portfolio's and case's had — this crate's `Cargo.toml`
also declares `[[bench]] name = "service_bench"`, so `cargo build
--release --bin organization-service` would fail the manifest parse
without it. Both fixed pre-emptively (mirroring the portfolio/case
fix before hitting the failure locally) and confirmed by a clean
build + migrate + boot against a real container + real Postgres.
