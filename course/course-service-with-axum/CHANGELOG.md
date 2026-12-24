# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec.md](./spec/index.md) — single source of truth (numbered §1–§18; live work queue in §13); [README.md](./README.md) — user-facing intro; [AGENTS.md](./AGENTS.md) — agent guide.

## [Unreleased]

### Fixed — the batch scan could merge a pair that was no longer proven

- An automatic merge scores the pair again from the two courses it has locked.
  If an edit since the scan read them means the pair may no longer be merged
  automatically, nothing is merged and the pair is queued as `Pending` with its
  new score and evidence.

### Fixed — a merge left instances, syllabus sections and links behind

- A merge now moves the duplicate's instances that are not deleted, its
  syllabus sections and its links to the survivor. The merge record lists what
  moved (`instances_moved`, `syllabus_sections_moved`, `links_added`).
- An instance cannot be created under a course being deleted or merged away,
  and a write through an instance's old course is a `404`.
- `course_merged_total` counts automatic merges too.

### Fixed — a merge could overwrite a concurrent edit

- A merge reads both courses after it has locked them. Its history row commits
  with it.
- A `DELETE` that waited on another delete, or a merge, of the same course or
  instance is a `404` and leaves the first deletion time.

### Fixed — an update racing a delete restored the record

- A `PUT` on a course (`/api/courses` or `/fhir/Basic`) or on an instance
  that ran while it was being deleted, or the course merged away, brought it
  back. It is now a `404`.

### Fixed — batch deduplicate lost data when a course had two duplicates

- The second automatic merge overwrote what the first had transferred to the
  survivor. Both are now kept.
- An automatic merge is one transaction and emits `merged` under the outbox
  transport. A pair either side of which was just deleted is skipped.

### Fixed — concurrent merges of one course

- A merge locks both courses and checks that both are still active. When one
  is not, it writes nothing and answers `409`.

### Changed — `axa` 0.25.0

- Upgraded to `axa` 0.25.0 and `axa-test` 0.16.0. TLS, database connections
  included, runs on `aws-lc-rs`.

### Changed — `axa` 0.20 to 0.24 (AXA-24)

- Also `axa-test` 0.11 to 0.15. No source change was needed.
- Production now refuses to boot with a setting `axa` renamed
  (`DATABASE_URL`, `LOCO_ENV`, `BODY_LIMIT_BYTES`,
  `HEADER_READ_TIMEOUT_SECONDS`, `HTTP_CSP`); before, it was ignored.

### Changed (breaking) — a remote Fluvio broker needs TLS (BUS-4)

- Fluvio connections can now use mutual TLS: `COURSE_FLUVIO_TLS_DOMAIN`,
  `_TLS_CA_FILE`, `_TLS_CERT_FILE` and `_TLS_KEY_FILE`. A broker that is not
  on loopback and has none is refused, and the relay does not start,
  unless `COURSE_FLUVIO_ALLOW_INSECURE=true`. Before this, events always
  crossed the network in clear.

### Changed — search and the review queue page by signed cursor (CUR-1)

- **Breaking:** `GET /api/courses/search` no longer takes `offset`. Follow
  `Link: rel="next"`. A `limit` of zero or above 500 is a `422`.
- `GET /api/courses/review-queue` now pages past its first 500 rows, and
  refuses a larger `limit` instead of clamping it.
- A searched query now pages too; `offset` was ignored with `q`.
- `CURSOR_KEY` signs the cursors and is **required in production**.
- The unfiltered listing breaks ties on `created_at` by id.

### Fixed — requests were counted only past the guard (AUD-M27)

- `http_requests_total` now also counts refusals, rate limits, timeouts, caught panics and unmatched paths.

### Fixed — a write during an index rebuild failed as busy (AUD-M13)

- A rebuild holds the directory's write lock until it is committed or
  dropped, so another engine in the process waits for it.

### Fixed — batch deduplicate coverage (AUD-M22)

- The scan compares each course with those sharing a deterministic identifier
  or its provider and course code, not only name-search hits.
- It pages by id, so an automatic merge no longer makes it skip courses.

### Fixed — request-path index writes run off the runtime (AUD-M21)

- A handler's search index write waited for the writer lock and committed on
  a runtime thread. It now runs on the blocking pool, and the response still
  waits for it.

### Added — `deduplicate` says what it covered (AUD-M19)

- The response has `all_records_scanned` and `all_pairs_compared`. A scan
  reads only part of a large registry, and nothing said so before. The
  coverage itself is unchanged.

### Fixed — search catch-up blocked the async runtime

- Catch-up wrote the index on an async worker thread. A slow write could hold
  up other tasks, the one returning a database connection included, until
  requests timed out waiting for one. The write now runs off the runtime.
- Two search engines on one index directory in one process now share a write
  lock, instead of the second failing with `LockBusy`.

### Added — search catch-up (AUD-G9)

- Each replica now catches its search index up with writes made elsewhere or
  missed here. New migration, four `course_search_*` metrics,
  `SEARCH_SYNC_INTERVAL_MS` and `SEARCH_SYNC_BATCH_SIZE`. The first start
  after upgrading reads every course once.
- `index_course` now replaces any document already held for the id, so a
  caller no longer has to delete it first.

### Fixed — default event topic (AUD-G13)

- The default topic is now `mxi-course-events`; Fluvio refuses the dots used
  before, so the real-broker relay could not publish with the default.

### Fixed — duplicates missed by name-only candidate selection

- A course with the same DOI (or other deterministic identifier), or the same
  provider and course code, under another title was never compared. It is now.
  **Creating one now answers `409`** (AUD-M17).
- Migration `2026120500000003` indexes those values.

### Fixed — duplicates missed among namesakes

- When more courses matched a name than the name search returns, a duplicate
  could be left out and not flagged. Every course with exactly that name is now
  compared too, up to 1,000 (AUD-M15).

### Added — `task search_reindex`

- `course-service task search_reindex` rebuilds the search index from the
  database in one commit. Stop the service first (AUD-M11).

### Fixed — concurrent writes left records out of the search index

- A write arriving while another was indexing failed with `LockBusy`: the
  record was saved but not indexed, so search and duplicate detection could
  not see it. Index writes now take turns (AUD-M10).
- To recover records already missed, run `task search_reindex` (below).

### Added — outbox metrics

- `/metrics.prom` now reports the event outbox backlog, the age of the next
  row to send, whether that read worked, and failed sends
  (`course_outbox_*`, AUD-M6).

### Fixed — soft-deleted records were never verified

- `/api/records/verify` skipped every soft-deleted course, so an edit to one,
  or a deletion made directly in the database, went unreported. Delete and
  merge now re-stamp the digests, and verification reads deleted rows.
- **Expect new mismatches:** a course deleted before this change keeps digests
  taken before its deletion, and is now reported as mismatched. That report
  does not show tampering, and does not rule it out. A course merged away used to have its digests cleared and report `unhashed`; those stay so.

### Changed — outbound TLS prefers post-quantum key exchange

- TLS now uses `rustls` on `aws-lc-rs` with `prefer-post-quantum`, so the
  hybrid `X25519MLKEM768` is offered first; a peer without it still gets a
  classical group. PostgreSQL connections are **not** covered:
  `sqlx` still takes `ring`. See
  [post-quantum cryptography](../../spec/post-quantum-cryptography/main-x-service.md). Test: `tests/post_quantum_tls.rs`.

### Fixed — a deleted course's instances are not served

- After a course was deleted, its instance list was a `404` but a single
  instance could still be read, updated and deleted by id under it. Those
  three now check the parent course first, as create and list did.

### Fixed — an update does not bring a deleted record back (SEC-B13)

- `PUT /api/courses/{id}` on a soft-deleted record answered `200` and the
  record was served again, its deletion undone with no audit row or event. `created_at` also came from the request; it is now kept. The SEC-B12 check no longer treats an inactive course as deleted.
  It is now `404`, and the deletion columns come from the stored row.

### Fixed — an instance created with the nil id no longer blocks the next

- `POST /api/courses/{id}/instances` stored a client-sent all-zeros `id`
  verbatim: the first such instance took it, and every later one, under any
  course, was a `500` on the primary key. It now mints a fresh id for the
  nil sentinel, as course create already did.

### Added — CourseInstance read, replace and delete over HTTP

- `tests/instances_http.rs`: an instance is reached only through its own
  course (read, update and delete under another course are `404`, and the
  instance is unchanged); an update is stored; a bad language tag is `422`;
  an unknown instance is `404`; a deleted instance is not served, nor
  deleted twice. It fails without the fix above.

### Fixed — a repeat delete is `404` and keeps the deletion time (SEC-B12)

- `DELETE /api/courses/{id}` on an already-deleted record answered `204`,
  re-stamped `deleted_at`, losing when it was really deleted, and emitted a
  second `deleted` event. It is now `404`, and the stored deletion
  time is left alone. `tests/delete_twice.rs`.

### Added — FHIR Basic and relay drain tests

- `tests/fhir_crud.rs`, the crate's first FHIR request tests (the
  controller was 29% covered with the DB suite): the `CapabilityStatement`;
  a `Basic` course create → read → `_id` search → update → delete →
  `404`; a non-JSON body on create and update and a `Basic` with no course
  name are client-error `OperationOutcome`s; a 5000-character name is
  `422` on create and refused on update (the native validation applies);
  an unknown id is `404` on read, update and delete.
- `tests/relay_drain.rs`: a failing sink publishes nothing, a working one
  stamps `published_at` without resending, and the retention purge removes
  published rows; no broker needed.

### Changed — axa 0.11

- `axa` 0.10 → 0.11 and `axa-test` 0.1 → 0.2. **Deploy settings change before
  the new binary goes out**: the database is `DB_URL`, not `DATABASE_URL`
  (production refuses to boot without it), and the test suites read `DB_URL`
  too. `HTTP_CSP`, `BODY_LIMIT_BYTES` and `HEADER_READ_TIMEOUT_SECONDS` are now
  `HTTP_CONTENT_SECURITY_POLICY`, `HTTP_REQUEST_BODY_LIMIT_BYTE_COUNT` and
  `HTTP_REQUEST_HEADER_READ_TIMEOUT_SECONDS`, and `LOCO_ENV` is not read.
- The health routes are `/_health/live`, `/_health/ready` and
  `/_health/startup`; `/_ping`, `/_health` and `/_readiness` answer `404`. The
  auth guard's public allow-list moved with them, and now also leaves
  readiness and startup public, so a probe needs no token.
- A database that cannot serve answers `503` with `Retry-After: 5`, not `500`.
  Responses carry `cross-origin-opener-policy`, `cross-origin-resource-policy`
  and `permissions-policy`, and a response that sets a cookie is `no-store`.

### Changed — axa 0.10

- `axa` 0.9 → 0.10. Its `testing` feature is gone: the test helpers come from
  the new `axa-test` 0.1 dev-dependency, imported as `axa_test::prelude` or
  `axa_test::TestServer`. Test code only; nothing at run time changes.

### Added

- **Match evidence** (spec §6.1, §13 T-33;
  `agents/share/match-evidence.md`). The `409` candidates,
  `POST /api/courses/match`, `check-duplicates` and every review-queue
  item now carry the matcher's `evidence`, and
  `course_match_scores.evidence` (migration
  `2026110900000001_add_review_evidence`) stores it. Value frequencies
  over the course name adjust the name's weight once the registry holds
  1 000 or more courses.

### Changed

- **The batch scan auto-merges only `proven` pairs.** A pair at or above
  `auto_merge_threshold` whose evidence is `consistent` (two courses
  sharing only a title) or `contradicted` (two different DOIs) is now
  queued as `Pending` instead of merged. Merged pairs are stored as
  `AutoMerged` and returned in the new `auto_merged_items`.

### Fixed

- The outbox relay's ack stamps `published_at` from this process's clock,
  the clock `purge_published` builds its retention cutoff on. It took
  Postgres `CURRENT_TIMESTAMP`, so drift between the two clocks purged
  delivered rows early or kept them late by the drift.

- **A freshly written course now passes `GET /api/records/verify`**
  (spec §13 T-32, repo `tasks.md` INT-V1). The write path computed the
  three record digests from the course the caller sent, before it was
  stored; verification recomputes them over the course as read back.
  Postgres keeps microseconds, so a caller's nanosecond `created_at` /
  `updated_at` read back as a different value and every such record
  was reported as tampered. Create, update and merge (the survivor)
  now write the row and its children, read the assembled course back on
  the same transaction through the read verification uses, and stamp
  all three digests over that with one `UPDATE` of the digest columns
  only (`courses` has no `updated_at` trigger). `course_links` are now
  read `ORDER BY created_at, id`, since the digest covers their order
  and the read had none. Audit and outbox behaviour is unchanged.
  `CourseInstance` rows carry no digests, so they are unaffected.
  **Records written before this fix keep their wrong digests and will
  still be reported as mismatched**; nothing re-stamps them, since a
  digest computed now would certify whatever the row now holds. A new
  DB test, `a_written_record_verifies`, failed before the fix and
  passes after.
- **`GET /api/audit/verify` checks the newest rows** (spec §13 LG-A1,
  repo `tasks.md` LG-A1). It ordered by `id`, a random UUID, so "the
  newest N" was an arbitrary N and a tampered recent row could be
  missed. It now orders by `created_at DESC, id DESC`. Digests are
  unchanged. A new DB test, `tests/audit_verify.rs`, failed before the
  fix and passes after.

### Changed — SeaORM replaced by sqlx

- **Persistence is sqlx with no ORM** (spec §10, §13 T-31;
  `spec/tech-stack/index.md` §5, after place, thing and event). All SQL
  is in `src/db/`, as 49 `query!` / `query_as!` / `query_scalar!`
  literals checked at compile time against the committed `.sqlx/`;
  there is no dynamic SQL. `SeaOrmCourseRepository` is now
  `PgCourseRepository`, over a `sqlx::PgPool`; `src/db/models.rs` holds
  seven plain row structs instead of fifteen SeaORM entities, with
  `chrono` timestamps, so the persistence boundary no longer converts
  to the `time` crate. The SQL of the two integrity-verification
  handlers and of the relay's retention purge moved into `src/db/`.
- **The `migration/` crate is removed.** The same seven migrations are
  sqlx's flat `migrations/<version>_<name>.up.sql` / `.down.sql`,
  embedded by `sqlx::migrate!` and recorded in `_sqlx_migrations`
  instead of `seaql_migrations`. `db migrate | down | reset | status`
  and the boot auto-migrate run through `axa::sqlx`. The resulting
  schema is identical (`pg_dump --schema-only` diff). An existing
  database migrated by the old code has no `_sqlx_migrations`, so sqlx
  would try to re-create its tables; there is no deployed data, so
  recreate it. The crate-local `.github/workflows/quality.yml` loses
  its `migration` clippy job; `test.yml` builds with
  `SQLX_OFFLINE=true`, since the macros would otherwise query its
  not-yet-migrated database at compile time.
- `axa` takes its `sqlx` feature instead of `sea-orm`; `sea-orm` and
  `sea-orm-migration` are gone from the tree (377 → 342 unique normal
  dependencies).
- A database error's message is now sqlx's text rather than SeaORM's
  (still `Error::Database`, still `500`); an update or soft delete
  that finds no row says so in this crate's words instead of SeaORM's
  "None of the records are updated". `db status` prints one line per
  migration to stdout.
- `[profile.release.build-override] strip = false`: with `strip = true`
  reaching proc macros, macOS refuses to load the stripped `sqlx-macros`
  dylib and a release build fails. The shipped binary is still stripped.

### Added

- Request limits per client through `axa::ratelimit`, in
  `src/client_limits.rs`, both off unless set: `RATE_LIMIT_PER_MINUTE`
  counts a client's requests, and `LOCKOUT_AFTER_FAILURES` the `401`s it
  earns in fifteen minutes. A client past either gets a `429` problem with
  `Retry-After`. Behind a proxy, `TRUSTED_PROXIES` must list it. A bad
  value stops the service at boot.

### Changed

- Handlers take `Json`, `Path` and `Query` from `axa::extract` instead of
  axum. A request they cannot read is answered with a problem whose
  `detail` says what was wrong, without quoting what was sent, where
  axum's rejection reached the caller as a bare status. Statuses are
  unchanged. FHIR handlers keep axum's.

### Changed

- API version negotiation comes from `axa::versioning` (axa's `versioning`
  feature). The crate's own version module is gone; it behaved the same,
  serving only `1.0` on `/api` paths. **An unsupported `Accepts-version`
  is now an RFC 9457 problem**, with `code` `unsupported_api_version` and
  `requested` and `supported` as members, where it was a plain JSON
  `{error, requested, supported}`.

- **Breaking: responses are bare JSON, and errors are RFC 9457 problems.**
  The `{success, data, error}` `ApiResponse` envelope is gone: a success is
  the payload itself, and an error is `application/problem+json` with
  `type`, `title`, `status`, `detail`, a lowercase `code` (`not_found`,
  `duplicate_candidate`, `validation`, `conflict`, `not_implemented`, …)
  and, where there is context, `errors` (a duplicate `409` carries its
  ranked candidates there, a `422` its field-scoped validation errors). A
  `500` has no `detail` and its cause is logged, where the old body sent the
  database error text. Statuses are unchanged, and FHIR errors stay
  `OperationOutcome`. `src/api/mod.rs` has `ok` and `ApiProblem` in place
  of `ApiResponse` and `ApiError`. See `spec/restful` §1.3.

### Changed

- **OTLP export comes from `axa::opentelemetry`** (axa's `opentelemetry`
  feature). `src/observability.rs` and its direct `opentelemetry*` and
  `tracing-opentelemetry` dependencies are gone, as is
  `tests/otlp_middleware.rs`. `App::init_logger` starts export,
  `App::with_telemetry` layers the request metric and `traceparent`
  header, and `App::on_shutdown` sends what is queued.
- **Breaking for deployments:** an unset `OTLP_ENDPOINT` now means export
  is off, where it meant `http://localhost:4317`. Plain `http` to a host
  other than this one stops the service at boot unless
  `OTLP_ALLOW_INSECURE=true`. The exported request span is axa's
  `http-request`, where it was `http.server.request`.

### Changed

- axa 0.6.1. Every error axa answers is an RFC 9457 problem,
  `application/problem+json`, with `code` in place of `error` and `detail` in
  place of `description`. Axum's own refusals, such as an unknown route's `404`,
  are problems too, and a violated unique or foreign key constraint answers
  `409`, not `500`. Successes, this service's own envelope, and FHIR errors do
  not change.

### Changed — Loco replaced by axa

- **Loco removed.** The service is now plain Axum plus shared helpers from
  [`axa`](https://github.com/publicprojects-io/axa). `App` holds ordinary
  functions, and `config/*.yaml` is gone: settings come from the environment
  (`APP_ENV`, `PORT`, `DATABASE_URL`, and the others listed in `axa::config`).
- **CORS is off in production** unless `CORS_ALLOWED_ORIGINS` lists origins.
- Production gains a 60-second request timeout and HSTS, and every response
  gains `x-content-type-options`, `x-frame-options`, and `referrer-policy`.
  `x-powered-by` is gone. Loco's `If-None-Match` comparison is also gone, which
  changes nothing here: this service sets no `ETag` of its own.

### Changed

- MSRV raised 1.96 → 1.97 (current stable 1.99 minus two; `ci/msrv.txt`).

### Added — optional Keycloak bearer acceptance; PASETO is now a feature (KC-1, 2026-09-29)

`keycloak` cargo feature (off by default): the blanket guard, the
`AuthUser` / `MaybeAuthUser` extractors also accept an
`Authorization: Bearer <Keycloak access token>`, verified by
`authentication-verifier`'s `keycloak` module and mapped onto the same
`Claims`, so ABAC, masking and audit are unchanged. Configured by
`COURSE_KEYCLOAK_URL` / `_REALM` / `_AUDIENCES` / `_ROLE_MAP[_FILE]` /
`_REQUIRE_VERIFIED_EMAIL`; unset URL => off; a malformed configuration logs
an error and leaves Keycloak off (fail-closed, service still boots). A token
beginning `v4.` is a PASETO; anything else is offered to Keycloak. An
unmapped Keycloak role grants nothing. New `auth::request_claims` and
`auth::enforce_request` (async) are what the middleware and extractors use; the sync `enforce` /
`bearer_claims` remain for the PASETO tests.

PASETO verification (`Verifier`, the boot key fetch, the rotation refresh)
moved behind the `paseto` feature, **on by default**, so a default build is
unchanged. `--no-default-features --features keycloak` builds a service with
no PASETO code. New `tests/keycloak_guard.rs` (DB-free) pushes real RS256
Keycloak-shaped tokens, served by a local OIDC provider
(`authentication_verifier::test_idp`), through the real guard: editor may
read/write but not delete/merge, admin may, unmapped roles are read-only,
expired / wrong-audience / garbage / PASETO-shaped-junk are 401. See
`agents/share/runbooks/keycloak-sso.md`.

### Fixed — criterion 0.8 deprecated `criterion::black_box` (2026-09-07)

Bumping `criterion` 0.5.1 → 0.8.2 (dev-dependency) turned `use of
deprecated function criterion::black_box` into a hard `clippy
--all-targets -- -D warnings` failure across all three bench files
(`matching_bench.rs`, `search_bench.rs`, `validation_bench.rs`) — 22
call sites total. Fixed by importing `std::hint::black_box` (the
function criterion's own deprecation notice points to) instead of
re-exporting it from `criterion`; every call site is unchanged text,
only the import moved. No behaviour change.

Verified: `cargo build --all-targets`, `cargo test --lib` (135
passed), `cargo clippy --all-targets -- -D warnings`, `cargo fmt
--check`, `cargo bench --no-run`, `cargo deny check` all clean.

### Added — persist the review queue to `course_match_scores` (T-27)

`POST /api/courses/deduplicate` classified pairs into the review band
and returned `ReviewQueueItem`s in the response, but never wrote them
anywhere — the `course_match_scores` SeaORM table existed precisely to
hold these rows and was referenced nowhere outside its own definition.

- `CourseRepository` gained `upsert_review_items` / `list_review_items`
  / `decide_review_item` (`src/db/mod.rs`), backed by a typed SeaORM
  `on_conflict(...).exec_with_returning(...)` upsert and a guarded
  `update_many().filter(status = 'Pending')` decision (rather than
  case-service's raw-SQL pattern, since `course_match_scores` is
  already a full typed entity here).
- `run_batch_dedup` now persists the candidates it finds in one batch
  after the scan completes, instead of holding them only in the
  response body.
- New `GET /api/courses/review-queue` (`?status=&limit=`) and
  `POST /api/courses/review-queue/{id}/decision`
  (`{"status": "Confirmed" | "Rejected", "reviewed_by": Option<String>}`),
  wired on both router surfaces + `ApiDoc`. First-writer-wins: an
  already-decided item is `422`, an unknown id is `404`.
- Pair order is normalized in application code
  (`models::review_queue::canonical_pair`, shared with the batch scan's
  own `seen_pairs` set) against the existing plain
  `UNIQUE (course_id, candidate_id)` constraint — no migration change.
  The stored/wire status tokens stay this crate's existing PascalCase
  (`Pending`/`Confirmed`/`Rejected`/`AutoMerged`) rather than switching
  to the family's lowercase convention, since the migration's own
  column default is `DEFAULT 'Pending'`. No `provenance` column (course
  has no bulk-import pipeline routing keyless duplicates here) and no
  `MaybeAuthUser` extractor, so `reviewed_by` is client-supplied,
  mirroring `MergeRequest::merged_by`.
- 3 new unit tests (`models::review_queue::tests`) + a new DB-gated
  integration test
  (`review_queue_persists_across_a_rescan_and_decides_once`) proving a
  batch run's candidates survive a fresh repository read, a decision
  applies exactly once, and a re-scan upserts the score while keeping a
  decided row's status. `cargo test --lib` 135/135 (was 132);
  `clippy --all-targets -- -D warnings` / `fmt --check` clean; full
  DB-gated suite green. See spec §13 T-27.

### Added — `TODO(fhir)`-marked fidelity-gap comments in the FHIR mapper (T-30)

`agents/share/fhir.md` §2 requires "every drop of fidelity is a
documented, `TODO`-marked gap, never silent," but `to_fhir_basic`'s
gaps were recorded only as prose in a doc comment. Converted the list
into `// TODO(fhir):` markers at the end of both `to_fhir_basic` and
`from_fhir_basic`, one per field, so a repo-wide `TODO` sweep finds
them mechanically. Corrected in passing: the original task text said
"twelve" fidelity gaps; the doc comment's own list is thirteen
distinct fields — a miscount, not a scope change. No behavioural
change: `cargo test --lib` 132/132 unchanged, `clippy`/`fmt` clean.
See spec §13 T-30.

### Added — real OpenTelemetry OTLP export (T-26, PRO-H12 slice 1 of 7)

- **2026-08-30**: new `src/observability.rs` — this crate carried no
  observability module at all before this change (unlike
  person/worker/event, PRO-H9, which each had a dead stub to replace).
  Close port of person-service's, itself a port of link-graph-service's
  original reference: the `tracing-opentelemetry` bridge over an
  OTLP/gRPC `SdkTracerProvider`/`SdkMeterProvider`, export-on-by-default
  at `OTLP_ENDPOINT` (default `http://localhost:4317`) with
  `service.name` from `OTLP_SERVICE_NAME` (default `course-service`).
  `observability::trace_mw` is layered as the outermost middleware on
  both of this crate's router-construction surfaces
  (`App::after_routes` and `api::rest::create_router`) — the same
  two-surface adaptation person/worker/event needed. Unlike those
  three, no `tonic` dev-dependency rename was needed: this crate
  carries no gRPC stub of its own, so the in-process OTLP collector
  tests take a plain `tonic = "0.14"` dev-dependency.
  `tests/otlp_export.rs` + `tests/otlp_middleware.rs` +
  `tests/otlp_collector/` (ported from person-service) prove real
  export against a real in-process gRPC listener. Verified
  independently: `cargo fmt --check`, `cargo clippy --all-targets -D
  warnings`, `cargo deny check`, and the MSRV check (`cargo +1.96
  check --all-targets`) all clean; `cargo test --lib` 132/132 (was
  124, +8 new); `cargo test --test otlp_export --test
  otlp_middleware` 4/4. See spec §13 T-26.

### Added — request-path observability middleware (T-18)

- **2026-08-29 (PRO-P8)**: `http_requests_total{path,status}` — declared
  since T-16 but never incremented — is now observed on the live request
  path by `crate::metrics::track_http_requests_mw`, layered via
  `route_layer` (not `layer`, so `axum::extract::MatchedPath` resolves)
  on both router surfaces: the loco production router
  (`App::after_routes`, `src/app.rs`) and the `tower::oneshot` test
  router (`create_router`, `src/api/rest/mod.rs`). The `path` label is
  the **matched route template** (e.g. `/api/courses/{id}`), not the raw
  request path, so a course `pid` never mints its own label series.
  Family-wide check found no sibling loco service actually wires this
  counter either (`http_requests_total` is declared-but-dead in all nine
  other entity services) — this is a fresh implementation, not a copy of
  an existing pattern. New DB-free test in `metrics::tests`.

### Added — declared MSRV (Rust 1.96)

- `Cargo.toml` declares `rust-version = "1.96"`, sourced from
  `ci/msrv.txt` and enforced by `scripts/ci-check.sh msrv`, which
  asserts the declared value matches that file and then compiles the
  crate — `--all-targets`, so benches and tests count — against the
  1.96 toolchain. Behaviour is unchanged; what changes is that the
  floor is now a checked claim rather than an unstated assumption.
  *(T-29, 2026-09-06: corrected from a stale "1.95 /
  `spec/rust-msrv-n-minus-3`" entry left over from before the
  repo-wide MSRV policy tightened from **current stable minus three**
  to **current stable minus two**
  (`spec/rust-msrv-n-minus-2/index.md`) — `Cargo.toml` had already
  moved to 1.96 with no accompanying changelog update, so
  `[Unreleased]` contradicted the manifest.)*

### Added — Durable event bus, real-broker sink (BUS-3, 2026-08-03)

`FluvioSink` (`src/relay.rs`) — the Phase-3 relay's real-broker
`EventSink`, behind this crate's own `fluvio` Cargo feature (off by
default; `fluvio` 0.50). One producer per topic, partitioned by record
`pid` per `agents/share/event-bus.md` §7. New env vars:
`COURSE_FLUVIO_ENDPOINT` (unset ⇒ unchanged `LoggingSink` default) and
`COURSE_EVENT_TOPIC` (default `mxi.course.events`). An endpoint
configured without the `fluvio` feature refuses to start the relay
rather than silently falling back to `LoggingSink` — that fallback
would mark outbox rows `published_at` without ever reaching the broker
the operator asked for. `compose.fluvio.yaml` + `Dockerfile.fluvio-cli`
provision a local SC+SPU broker for opt-in manual runs (not part of
any automated CI stage); `tests/fluvio_relay.rs` is a feature-gated,
`#[ignore]`d live-broker round-trip, verified by compiling under
`--features fluvio` rather than an actual execution (no broker is
stood up in this repo's CI). Copy-adapted from case-service's BUS-1
reference implementation. Also corrects a stale claim in this crate's
own docs (spec §7.2/§13, `AGENTS.md`) that course had "no durable
outbox, in-memory events only" — untrue since the T-21/T-22 outbox +
relay landed 2026-07-08; the family-wide `agents/share/overview.md`
capability matrix carries the same stale claim but is out of this
change's scope (handled separately).

### Changed — loco-rs 1.0.1 (2026-08-02)

- **loco-rs 0.16 → 1.0.1**: sea-orm 1.1 → 2.0, sea-orm-migration → 2.0,
  sea-query → 1.0. This is the family's first "person-style" crate to
  migrate (explicit `default-features = false` feature list rather than
  the loco-style default set), so it's the first to hit the feature
  renames: `auth_jwt` → `auth`, `bg_pg` → `worker`. The renamed features
  gate exactly what they did before (the unused `bgworker::Queue`
  scaffold in `src/app.rs` still compiles); no code depended on the old
  names beyond the `Cargo.toml` feature list itself.
- A `useless_conversion` in `src/db/outbox.rs` from a now-redundant
  `.into()` after `Expr::current_timestamp()`.
- No PK-width fallout: this crate's tables don't use loco's
  `ColType::PkAuto` schema-DSL helper (the outbox already keys on
  `i64`), so the 64-bit-primary-key change that touched every
  loco-style crate in this migration doesn't apply here.
- No behavioural change; verified with the full DB-gated suite (15
  tests, unchanged count) against a freshly migrated Postgres 18.

### Added — key rotation and policy hot-reload without a restart (2026-08-01)

AU-2, the loco-style half of the rollout (case was the reference; the
five axum-style services landed the same day as AU-1).

- **The verifier and the ABAC policy are now reloadable holders**
  (`ReloadableVerifier` / `ReloadablePolicy`) that the blanket guard
  **and** the bearer extractors read per request. They were boot-only
  `OnceLock` snapshots, so a rotated key set or an edited policy could
  not have reached a running process at all.
- **`spawn_key_refresh`** re-fetches `COURSE_PASETO_KEYS_URL` every
  `COURSE_PASETO_KEYS_REFRESH_SECS` (default 3600; `0` disables; a no-op
  when the URL is unset). A failed fetch **keeps the current key set** —
  a transient auth-service outage must not lock every caller out.
- **`spawn_policy_watcher`** polls `COURSE_ABAC_POLICY_FILE`'s mtime every
  15 s and calls `reload_policy()`; a malformed edit falls back to the
  built-in default rather than leaving the service unprotected.
- **`tests/enforcement.rs`** — the activation proof, new here and in its
  own binary, carrying a minimal builder for the production router since
  this crate's other tests do not boot one.
- New environment variable: `COURSE_PASETO_KEYS_REFRESH_SECS`.

### Fixed — the DB-gated suite ran for the first time (2026-08-01)

- **`POST /api/courses` stored an all-zeros `id` verbatim.** `Course::id`
  mints a fresh UUID via `#[serde(default)]`, but a serde default only
  applies to an *absent* field — an explicit nil UUID (a widespread "you
  pick" sentinel, and what the event service already treats as one) was
  written through. The first such create claimed the nil id; every later
  one died on `duplicate key value violates unique constraint
  "courses_pkey"` with a `500`. The handler now mints on nil.
- **Test fixtures fought the duplicate detector.** Integration courses
  were named `Integration <suffix> <micros>`; consecutive microsecond
  timestamps share nearly every leading digit, so two such names scored
  ~0.92 on Jaro-Winkler and each create after the first came back `409
  DUPLICATE_CANDIDATE`. Swapping in a random UUID was not enough — the
  constant `Integration ` prefix kept Jaro-Winkler's prefix bonus at
  ~0.88. Names now lead with the random token, so they differ from the
  first character. The detector was never wrong here; the fixtures were.

  Suite: 14/14 green vs Postgres 18; crate enrolled in
  [`ci/db-suites.txt`](../../ci/db-suites.txt).


### Changed — `Config::from_env` gained a testable seam and more variables (2026-07-23)

- The env overlay moved into a pure `Config::from_source(lookup)`;
  `from_env` is now a two-line delegation to it. This makes the
  variable-to-field mapping unit-testable without mutating the process
  environment — which matters because `std::env::set_var` is `unsafe`
  in the 2024 edition (this crate forbids `unsafe`) and process env is
  global state that makes parallel tests flaky.
- Added variables: `SEARCH_CACHE_SIZE_MB`, `STREAMING_BROKER_URL`,
  `STREAMING_TOPIC` (the previously-unreachable config fields).
- A blank or whitespace-only value now counts as **unset** rather than
  overwriting the default with an empty string, and typed values
  tolerate surrounding whitespace (a `.env` line like `SERVER_PORT = 9090 `).
- Pinned by five unit tests; behaviour is otherwise unchanged.

### Security

- **SEC-M1: input-size caps on the `Course` payload.** The FR-21..FR-28
  validator enforced semantic rules but capped no field's *size*, so a
  single multi-megabyte text field or a huge array (or a huge `instances`
  list) could be a CPU/memory `DoS` against the matcher's O(n·m)
  Jaro-Winkler / Levenshtein / Jaccard scoring, amplified across
  `check-duplicates`. `validate_course` / `validate_instance` now also
  bound every scalar text field (`MAX_TEXT_LEN = 1024`), string-array
  cardinality + per-entry length (`MAX_ARRAY_LEN = 256` / `MAX_ITEM_LEN =
  512`), and the cardinality of the language/struct lists (`identifiers`,
  `syllabus_sections`, `instances`, `links`) — returning field-scoped
  `422`s *before* the record is stored or matched. The caps are factored
  into `course_size_caps` / `cap_*` helpers. `course_code` keeps its
  stricter FR-22 1..=100 cap; the BCP-47 language entries keep their FR-24
  length bound. Unit tests: oversized text / array / array-item / huge
  `instances`, plus a within-caps large record accepted.

- **SEC-G5: blanket guard switched from prefix-gate to guard-all
  (deny-unless-public).** `auth::enforce` previously returned `Ok`
  (bypassing auth) for any path **not** under `/api` and **not** under
  `/fhir`, leaving out-of-prefix routes (`/`, `/admin`, …) unguarded when
  enforcement was on. It now denies by default: only the small
  `is_public_path` allow-list (`/_health`, `/_ping`,
  `/api-docs/openapi.json`, `/swagger-ui*`, `/metrics.prom`, `/api/health`,
  `/fhir/metadata`) is public; every other route requires a valid bearer
  token. Removed the now-dead `API_PREFIX` / `FHIR_PREFIX` /
  `PUBLIC_API_PATHS` constants and the `is_api_path` / `is_fhir_path`
  helpers.
- **SEC-G6: trailing-slash normalisation in `derive_action`.** A path is
  now `trim_end_matches('/')`-normalised before the destructive-suffix
  check, so `POST /api/courses/merge/` (and `//`) stays `Destructive`
  rather than being silently downgraded to `Write` — which would let a
  non-admin `access=write` caller reach a destructive op.
- **SEC-B6: relay claims outbox rows with `FOR UPDATE SKIP LOCKED`.** The
  Phase-3 relay drained via a plain unlocked `SELECT … WHERE published_at IS
  NULL`, so with more than one instance every relay would **double-ship** the
  same rows. `drain_once` now runs in a transaction and `unpublished` claims
  rows with `FOR UPDATE SKIP LOCKED` (a second relay skips locked rows; the
  lock releases on commit). Delivery stays at-least-once (consumers dedupe on
  `event_id`).

### Fixed

- `src/api/rest/mod.rs` had rustfmt drift (test-module comment/line
  wrapping) that broke the crate's `cargo fmt --check` gate.
  Reformatted with `cargo fmt`; no behavioural change, 42 lib tests
  and clippy `-D warnings` unchanged and green.

## [0.3.0] — 2026-06-15

### Added

- **Prometheus metrics — `GET /metrics.prom`** (T-16). A new
  process-wide `prometheus::Registry` (`src/metrics.rs`, behind a
  `OnceLock` reached via `Metrics::global()`) is served at the
  application **root** path `/metrics.prom` in text-exposition format
  (`text/plain; version=0.0.4`) by a loco controller route
  (`metrics_routes()` in `src/api/rest/mod.rs`, mounted at root like the
  docs; also wired into `create_router` for the Axum test surface). The
  metric set: `course_created_total`, `course_updated_total`,
  `course_deleted_total`, `course_merged_total` (plain counters,
  incremented one per success path in the create/update/delete/merge
  handlers) plus a labelled `http_requests_total` (`path`/`status`)
  declared for a future request middleware. The endpoint is public (no
  bearer token needed to scrape) and carries a `#[utoipa::path]`
  annotation so it appears in the OpenAPI document. New DB-free tests:
  registry render + counter increment (`metrics::tests`) and root
  mounting of the metrics route (`api::rest::tests`). Brings parity with
  the sibling services, which already expose Prometheus metrics.

### Fixed

- **Dockerfile non-root user was named `mpi`** (Master Patient
  Index) — leftover from the person-service copy-adapt. Renamed
  to `course` across the `useradd`, `USER`, and four `--chown`
  references so the layer audit and any future ps-output during
  troubleshooting names the actual service, not its sibling.
  Behavioural no-op (same uid 1000, same /app layout); cleanup
  only.
- **OpenAPI `info.version` was hardcoded `0.1.0`.** After the
  v0.2.0 cut, the spec served at `/api-docs/openapi.json` (and
  rendered by Swagger UI) still advertised v0.1.0 — any consumer
  pulling the schema for codegen would have stamped the wrong
  version on generated clients. Replaced the literal with
  `env!("CARGO_PKG_VERSION")` so the OpenAPI info can't drift
  from the crate version again.
- **`handlers.rs` doc comments overstated the `not_implemented`
  surface.** Header doc claimed "a couple of placeholder routes",
  and the handler's own doc said "every endpoint not yet ticked
  off in `spec.md §13` routes here". Only one route uses the shim
  (`GET /api/courses`, deliberately parked per §9); §13 itself is
  fully closed except T-15 (auth). Rewrote both doc comments to
  name the single endpoint and explain why it stays.

### Documentation

- **Doc-harmonization pass** reconciling the SDD artefacts with the
  shipped T-16 state and the version bump to 0.3.0:
  - **Unit-test count 35 → 42** everywhere it was quoted (spec §11,
    §14, `index.md` ×2, `agents/testing.md` ×2). The count had not
    been reconciled after T-16's metrics tests landed; this pass also
    adds three new DB-free tests (a live `GET /metrics.prom` via
    `tower::oneshot`, a `canonical_pair` order-independence pin, and a
    batch-dedup FR-9 threshold-band classification pin), bringing the
    real total to 42.
  - **spec §14** gains a **Metrics** row (Prometheus `/metrics.prom`,
    T-16) and the Tests row reads 42.
  - **spec §15 roadmap** re-cut: v0.3 marked **shipped** (T-16 + this
    pass); JWT (T-15) + Fluvio + the `http_requests_total` middleware
    moved to v0.4; syllabus sub-resource → v0.5; LMS round-trip → v0.6+.
  - **Toolchain floors bumped** to the mandated stack: `Dockerfile`
    builder `rust:1.93-slim` → `rust:1.95-slim`; `docker-compose.yml`
    and `index.md` `postgres:17-alpine` → `postgres:18-alpine`;
    `index.md` prerequisites Rust 1.93+/PostgreSQL 17+ → Rust 1.95+
    (2024 edition) / PostgreSQL 18+.
  - **Worked examples added**: `GET /metrics.prom` scrape output and a
    `409 Conflict` duplicate-on-create response shape (FR-1 / FR-20,
    `ScoredCandidate[]` under `error.details`) in both `index.md` and
    `agents/restful.md`; `agents/restful.md` Health & ops table gains a
    `/metrics.prom` row.
  - **spec §10** documents why `sea-orm` retains the `with-time`
    feature (older-service convention shared across the first-converted
    loco services); cross-service harmonization to `with-chrono` is
    queued as **T-17** and the `http_requests_total` request-path
    middleware + end-to-end metrics integration test as **T-18** in §13.

## [0.2.0] — 2026-06-05

### Added

- **SeaORM entities** (T-2). One module per migration table in
  `src/db/models.rs`: `providers`, `courses`, `course_identifiers`,
  `course_links`, `course_instances`, `syllabus_sections`,
  `audit_log`, `course_match_scores`, `course_merge_records`. JSONB
  columns typed as `serde_json::Value` and rehydrated by the
  repository.
- **`SeaOrmCourseRepository` CRUD** (T-3). `create` / `get_by_id` /
  `update` / `soft_delete` / `list` round-trip courses + identifiers
  + links transactionally. Status / link-type / interactivity-type
  enums map to lowercase / kebab-case strings via a small
  serde-backed helper; collection fields ride on JSONB columns.
  `instances` + `syllabus_sections` deferred to T-8 (sub-resource).
- **Tantivy `SearchEngine`** (T-4). `CourseIndex` + `CourseIndexSchema`
  in `src/search/index.rs` carry `id` (STRING / stored) and TEXT
  fields for `name`, `alternate_names`, `course_code` (STRING),
  `provider_id` (STRING), `provider_name`, `keywords`, `teaches`,
  `identifiers`. `SearchEngine::index_course` / `search` /
  `fuzzy_search` / `search_by_name_and_provider` / `delete_course`
  follow the family pattern (reader reload after every commit;
  multi-token fuzzy via `BooleanQuery` of `FuzzyTermQuery` per
  alphanumeric run).
- **Matching adapter** (T-6). `matching::adapter::to_matcher_course`
  projects the rich service `Course` down to the slim
  `course_matcher::Course` shape, with 1:1 routing of
  `IdentifierType → IdentifierScheme`, `EducationalLevel`, and
  `LearningResourceType`. `CourseMatcher::match_courses` and
  `find_matches` now drive `course_matcher::MatchingEngine` for real,
  no longer stubbed.
- **Validation module** (T-5). `src/validation/` enforces FR-21..FR-28:
  required non-blank `name`, `course_code` 1..=100 chars, sane
  credits cap, plausible BCP-47 codes on `in_language` and
  `available_language`, `http(s)://` scheme check on every URL field
  (course `url`, `image[*]`, `same_as[*]`, identifier `url`),
  `schedule.end_date ≥ start_date`, ordered enrollment window, and
  `maximum_attendee_capacity ≥ enrolled_count`. Nested-instance
  errors carry an `instances[i].` path prefix so the `422` body
  points the caller at the exact field.
- **REST handlers FR-1..FR-5 + FR-7** (T-7, partial). `POST /api/courses`
  validates → blocks via `search_by_name_and_provider` → scores
  candidates → returns `201` + `Course` on success, `409` +
  ranked `ScoredCandidate[]` on duplicate, `422` + field errors on
  validation failure. `GET /api/courses/{id}`, `PUT`, `DELETE`
  (soft-delete) wired against the SeaORM repository. `GET
  /api/courses/search` runs `search` or `fuzzy_search` (per
  `?fuzzy=true`), falls back to `list` for empty queries, returns
  the `{items, total}` envelope FR-19 mandates. `POST
  /api/courses/check-duplicates` runs the same blocker + scorer as
  the create handler without writing. `ApiResponse::error_with_details`
  surfaces validation errors and ranked candidates under `details`.
  FR-6 (match-against-existing), FR-8 (merge), FR-9 (batch dedup),
  FR-14..FR-16 (audit / privacy) continue to return 501.
### Added

- **`GET /api/courses/{id}/instances/{instance_id}`** — wires the
  single-instance read path that was stuck on `not_implemented` even
  though `list` / `create` / `update` / `delete` were all
  shipped. Drives the existing `CourseRepository::get_instance` so
  the front-end can deep-link straight to one offering without
  fetching the whole parent. Annotated for OpenAPI.

### Fixed

- **spec.md §11 / §15 / §16 stale milestones.**
  - §11 Testing Strategy referenced a
    `docker-compose.test.yml` that has never existed; rewrote
    against the real `--ignored` integration flow + the regular
    docker-compose.yml's postgres service. Filled in per-layer
    test counts (35 unit / 14 bridge / 12 integration).
  - §15 Roadmap listed v0.2..v0.4 as future work though every
    task in those buckets (T-2..T-14) has landed. Re-cut the
    roadmap: v0.2 = shipped, v0.3 = JWT auth + Fluvio adapter,
    v0.4 = syllabus-section sub-resource (the actual remaining
    gap), v0.5+ = LMS round-trip.
  - §16 OQ-3 ("Should `CourseCode` be deterministic? To be decided
    in T-6") marked **resolved**: provider-scoped via rule R-1
    (`provider_id + normalised(course_code)` → 1.0), not promoted
    to the `is_deterministic()` set.

- **spec.md §9 / §13 / §14 still had stale "MVP scaffold" claims.**
  §9 said `501` was returned "for any endpoint not yet implemented
  in the MVP scaffold" — true at v0.1 but only `GET /api/courses`
  (list-without-search) remains 501 today. §13 T-3 said
  "audit-log writes still pending alongside T-9 event publisher" —
  T-9 shipped iterations ago. §14 Implementation-Status table
  showed "Skeleton...REST routes return 501 🚧 in progress",
  "instances + syllabus pending T-8", and "Tests 27 unit + 14
  bridge" — all outdated. Rewrote the row set against current
  numbers (35 unit + 14 bridge + 12 integration + 3 benches; 9
  SeaORM modules; T-6 phonetic bonus called out).

- **AGENTS.md `Where work lives` table** marked `src/validation/`
  and `src/privacy/` as "(planned, T-5/T-10)" though both shipped.
  Promoted both rows and added entries for audit / streaming /
  bridge tests / integration tests / benchmarks / OpenAPI so the
  table maps the whole current surface.

- **agents/models.md `CourseInstanceStatus` column omitted the wire
  shape.** Listed the Rust variants in PascalCase but didn't mention
  the snake_case JSON / DB encoding (`enrollment_open`, not
  `EnrollmentOpen` or `enrollmentopen`). A client writing
  `"status": "EnrollmentOpen"` from this table alone would have
  hit a serde-rejected payload. Added the JSON wire-shape note.
- **agents/models.md + agents/matching.md "planned T-2 / T-6"
  pointers** dropped to "shipped" — both modules have been live
  for several iterations. Also added a Phonetic-bonus subsection
  to agents/matching.md pointing at the matcher's T-6 work
  (`+0.05` capped at `0.95`, initial-letter-preserving).

- **index.md curl examples were unreachable.** Used
  `http://localhost:8080` while docker-compose maps the service to
  host port 8084 — copy-pasting any example from the index hit the
  wrong (or no) service. Rewrote every example to 8084.
- **index.md match example shipped `threshold` in the body.** Same
  drift as the front-end's match page: the handler accepts a
  `Course`-shaped body, the `threshold` field is silently dropped
  on the wire. Removed it and added a comment naming where the
  threshold cutoff actually applies (client-side, post-response).
  Added a Swagger UI / OpenAPI pointer to the bottom of the
  "worked examples" block.

- **agents/testing.md was advertising aspirational tests.** Unit-
  test table marked `matching::adapter`, `validation`, `search`,
  `privacy` as "planned T-X" for tasks that all shipped; bench
  block tagged "planned T-13" though benches landed; integration
  block referenced a `docker-compose.test.yml` that has never
  existed. Rewrote against the real layout: 35 unit tests broken
  down per-module (db / matching / matching::adapter / search /
  validation / streaming / privacy / handlers), the 14 bridge tests,
  the 12 #[ignore]-tagged integration tests with the actual
  Postgres bring-up commands, and the three criterion benches.

- **README was advertising the wrong product.** Status block
  claimed "MVP scaffold — REST routes return 501 Not Implemented"
  long after FR-1..FR-9 and FR-14..FR-18 shipped. Testing block
  marked the bridge suite (T-11) and benches (T-13) as planned
  even though both had landed, and linked to a
  `docker-compose.test.yml` that has never existed. "Next
  milestones (T-2..T-7)" listed a backlog that was 100% complete.
  Rewrote the Status, API, Testing, and Status-summary sections
  against the current state and added the
  `/swagger-ui` + `/api-docs/openapi.json` pointers.

- **agents/restful.md SearchQuery table was aspirational.** Listed
  `educational_level` / `language` / `provider_id` query filters
  that were never implemented and described the handlers as "stubs
  in MVP". Rewrote against the actual `SearchQuery` struct: `q` /
  `limit` / `offset` / `fuzzy` / `phonetic` (no-op) /
  `mask_sensitive` (no-op), with notes on the empty-query → `list`
  fallback and where the Soundex behaviour actually lives. Added a
  pointer to the live `/swagger-ui` + `/api-docs/openapi.json`
  endpoints.

- **`GET /api/courses/{id}` was returning `instances: []`.** FR-2
  mandates the embedded instances collection, but the T-3 repository
  rounds-trip leaves the field empty (instances live in their own
  child table). The `get_course` handler now calls
  `list_instances(&id)` after the repository fetch and embeds the
  result. List + update views stay cheap (no hydration). The
  front-end detail view's `course.instances` rendering becomes
  populated for the first time.

### Changed

- **`ScoredCandidate` wire shape** — added flat `name` and optional
  `course_code` fields next to the existing `course_id`, so the
  front-end can render `/api/courses/match` /
  `/api/courses/check-duplicates` hit lists without a per-row
  round-trip back to `GET /api/courses/{id}`. Both
  `find_probable_duplicates` and `score_all_blocked_candidates`
  populate them from the hydrated candidate. Schema and
  OpenAPI spec updated automatically via the existing `ToSchema`
  derive.

### Added

- **Integration test suite** (T-12). `tests/api_integration_test.rs`
  drives `tower::ServiceExt::oneshot` against the full Axum router
  with real PostgreSQL + Tantivy + the in-memory event publisher.
  12 tests, all `#[ignore]`-tagged so `cargo test --lib` stays fast:
  - `health_returns_ok`
  - `create_get_update_softdelete_lifecycle`
  - `validation_failure_returns_422_with_details`
  - `search_finds_created_record`
  - `check_duplicates_flags_a_clone`
  - `match_endpoint_returns_ranked_candidates`
  - `merge_folds_duplicate_into_main`
  - `batch_dedup_returns_response_shape`
  - `instance_subresource_round_trips`
  - `audit_log_records_create_then_update`
  - `masked_view_clears_provider_and_instructors`
  - `gdpr_export_envelopes_the_record`
  `tests/common/mod.rs` builds `AppState` against env-configured
  Postgres + a process-shared Tantivy `TempDir`. Run with
  `cargo test --test api_integration_test -- --ignored` against a
  migrated DB (see `podman compose up -d`).
- **OpenAPI via utoipa** (T-14). Every wired handler carries a
  `#[utoipa::path]` block; every public domain type (`Course`,
  `CourseInstance`, `Schedule`, `Session`, `CourseIdentifier`,
  `IdentifierType`, `CourseLink`, `LinkType`, `CourseStatus`,
  `EducationalLevel`, `LearningResourceType`, `InteractivityType`,
  `EducationalCredential`, `CredentialCategory`, `Syllabus`,
  `Provider`, `ProviderKind`, `MergeRequest`/`Response`/`Record`/
  `Status`, `BatchDeduplicationRequest`/`Response`, `ReviewQueueItem`/
  `ReviewStatus`, `MatchBreakdown`, `ValidationError`, `AuditEntry`,
  plus handler-local `HealthResponse`, `SearchQuery`, `SearchResponse`,
  `ScoredCandidate`, `AuditQuery`) derives `ToSchema`. `SearchQuery`
  and `AuditQuery` also derive `IntoParams` so query-string args are
  documented. `ApiDoc` aggregator + Swagger UI mounted at
  `/swagger-ui`; raw OpenAPI 3 JSON at `/api-docs/openapi.json`.
  Tagged into 7 groups (`health`, `courses`, `instances`, `search`,
  `matching`, `privacy`, `audit`).
- **Criterion benchmark suite** (T-13). Three benches establish
  perf baselines:
  - `benches/matching_bench.rs` — `match_courses` on a fully-populated
    pair, the deterministic short-circuit path, and `find_matches`
    ranking 100 candidates.
  - `benches/search_bench.rs` — `index_course` on one row,
    exact `search`, `fuzzy_search`, and `search_by_name_and_provider`
    all against a 100-row index.
  - `benches/validation_bench.rs` — `validate_course` on a
    populated record exercising every FR-21..FR-28 branch.
  `criterion = "0.5"` added as dev-dep with three `[[bench]]`
  targets. Run with `cargo bench`.
- **Batch dedup** (T-7c, FR-9). `POST /api/courses/deduplicate`:
  - Pages through every active Course via
    `CourseRepository::list(100, offset)`.
  - For each probe, blocks via `search_by_name_and_provider`, dedupes
    reverse pairs via `canonical_pair` (lexicographic UUID ordering).
  - Below `threshold` → skipped.
  - Above `auto_merge_threshold` → auto-merge inline (same fold +
    record_merge + audit + `CourseMerged` event pipeline as the
    interactive merge handler; soft-deleted ids are tracked in-memory
    so the same row isn't auto-merged twice in the same pass).
  - Between thresholds → `ReviewQueueItem { status: Pending,
    detection_method: "BatchScan", … }` returned in the response
    body (DB-backed review queue persistence deferred).
  - Validates `threshold ∈ [0,1]`, `auto_merge_threshold ∈ [0,1]`,
    `auto_merge_threshold ≥ threshold`; 422 otherwise.
- **Match + Merge handlers** (T-7b, FR-6 + FR-8).
  - `POST /api/courses/match` — scores the request body against every
    blocked candidate (via `search_by_name_and_provider`), returns
    `ScoredCandidate[]` sorted by descending score; the front-end
    applies its own threshold. Empty `name` → 422.
  - `POST /api/courses/merge` — folds `duplicate_course_id` into
    `main_course_id`. Pure `fold_duplicate_into_main` helper unions
    free-text collections (`alternate_names`, `keywords`, `same_as`,
    `image`, `about`, `in_language`, `teaches`, `assesses`,
    `competency_required`, `course_prerequisites`,
    `available_language`, `financial_aid_eligible`), records the
    duplicate's primary name as `[former] <name>` on
    `alternate_names`, dedupes identifiers by `(scheme, value)`, and
    appends a `LinkType::Replaces` link from main → duplicate. Then:
    update main + reindex, soft-delete duplicate + remove from index,
    insert a `course_merge_records` row, audit + emit
    `CourseUpdated` + `CourseDeleted` + `CourseMerged` events.
    `MergeResponse { merge_record, main_course }` mirrors the
    family-wide shape. `CourseRepository::record_merge` is the new
    write surface.
- **Privacy** (T-10, FR-15 + FR-16). `src/privacy/mod.rs`:
  - `mask_course(&Course) -> Course` — clears the course `provider_id`
    and every nested `instances[*].instructor_ids`; replaces each
    `instructor_names[*]` with `[REDACTED]`. Returns a fresh value;
    the input is not mutated.
  - `export_course(&Course) -> Value` — GDPR Article-15 envelope
    `{exported_at, source, schema, course}` wrapping the full
    unmasked record so a data subject (provider, instructor, or
    learner) can be served the data we hold.
  - `GET /api/courses/{id}/masked` (FR-16) and
    `GET /api/courses/{id}/export` (FR-15) wired.
- **Audit + event streaming** (T-9, FR-14 / FR-17 / FR-18).
  - `src/db/audit.rs` — `AuditLogRepository::{log_create, log_update,
    log_delete, list_for_entity, list_recent}`. `AuditEntry` is the
    public read shape.
  - `src/streaming/mod.rs` — `CourseEvent` (with `course` / `instance`
    constructors), `EventKind` (`CourseCreated`, `CourseUpdated`,
    `CourseDeleted`, `CourseMerged`, `CourseInstanceCreated`,
    `CourseInstanceUpdated`, `CourseInstanceDeleted` — PascalCase),
    `EventPublisher` trait, `InMemoryEventPublisher` MVP capturing
    events in an `Arc<Mutex<Vec<_>>>` so the planned integration
    suite (T-12) can assert on them.
  - `AppState` now carries `audit_log: Arc<AuditLogRepository>` and
    `event_publisher: Arc<dyn EventPublisher>`.
  - Create / update / soft-delete handlers for Course AND
    CourseInstance call `audit_log.log_*` and `event_publisher.publish`
    fire-and-forget (warn on failure, do not fail the request).
  - `GET /api/courses/{id}/audit` and `GET /api/audit/recent` wired
    with an optional `?limit=` (default 20). Fluvio adapter under
    feature flag deferred.
- **Instance sub-resource** (T-8). `CourseRepository` grows
  `list_instances` / `get_instance` / `create_instance` /
  `update_instance` / `soft_delete_instance`. Round-trips the
  `course_instances` row plus its JSONB `schedule` blob. Four new
  handlers under `/api/courses/{id}/instances`:
  - `GET` — lists active instances, sorted `schedule.start_date DESC
    NULLS LAST` (sort in-memory after hydration since `schedule` is
    JSONB). FR-10.
  - `POST` — validates via `validate_instance`, returns `201`. FR-11.
  - `PUT /{instance_id}` — replaces. FR-12.
  - `DELETE /{instance_id}` — soft-delete. FR-13.
  Parent-course existence is enforced for FR-10 / FR-11 (returns
  `404` if the course is missing or soft-deleted).
- **Changed.** `CourseInstanceStatus` and `CourseMode` now serialise
  as `snake_case` so `EnrollmentOpen` round-trips against the DB
  `CHECK` constraint as `enrollment_open` (was `enrollmentopen`).
- **Bridge test** (T-11). `tests/duplicate_detection.rs` drives
  service-side `Course` records through `to_matcher_course` and the
  canonical `MatchingEngine`, pinning identical-clone scoring,
  Jaro-Winkler typo tolerance, all three deterministic short-circuits
  (DOI / Wikidata / `same_as` URL / shared-provider + course-code),
  negative cases (LMS-id alone, same code at different providers,
  wholly unrelated titles), per-enum field routing
  (`provider_id`, `EducationalLevel`, `LearningResourceType`,
  `Custom` identifier scheme labels), and the strict-⊆-default
  config-preset invariant. 14/14 pass. `matching::matcher_lib` is now
  a plain `pub use`, not test-gated, so the bridge can import the
  matcher types without re-declaring the dependency.
- **Tests.** 27/27 unit + 14/14 bridge — enum round-trip,
  active-model carrying, index lifecycle, exact / fuzzy / provider-
  scoped search, index deletion, identical-records-score-one, DOI
  deterministic short-circuit, find-matches ordering, adapter
  routing rules, every FR-21..FR-28 validation branch, and the full
  matcher-contract bridge suite.

## [0.1.0] — 2026-06-04

Initial scaffold for the Course Service. Models, REST routing, and
docs land; handlers are 501-stubs that the next milestones flesh out
per `spec.md §13` task queue.

### Added

- **Domain model.** `Course` (schema.org/Course-aligned, with full
  Thing + CreativeWork + LearningResource inheritance flattened),
  `CourseInstance` (schema.org/CourseInstance with `Schedule`,
  `CourseMode`, `CourseInstanceStatus`), `Provider` (issuing
  organisation), `CourseIdentifier` (schema.org/PropertyValue shape
  with 12 schemes + `is_deterministic()` discriminator), `Syllabus`
  (hierarchical), `EducationalCredential`, `MergeRequest` /
  `MergeRecord` / `MergeResponse`, `ReviewQueueItem`.
- **REST scaffold.** Axum router under `/api` with route table for
  every FR-1..FR-16 endpoint. Handlers return `501 Not Implemented`
  via the standard `ApiResponse` envelope so the front-end can
  develop against the actual error shape today.
- **Service binary.** `src/main.rs` mirrors person-service:
  `Config::from_env → DB → SearchEngine → CourseMatcher → AppState
  → serve`. Honours `RUST_LOG` via `EnvFilter`, masks DB credentials
  in startup logs.
- **Config.** `Config::from_env` reads `DATABASE_URL`,
  `DATABASE_MAX_CONNECTIONS`, `DATABASE_MIN_CONNECTIONS`,
  `SERVER_HOST`, `SERVER_PORT`, `GRPC_PORT`, `SEARCH_INDEX_PATH`,
  `MATCHING_THRESHOLD`, `OTLP_SERVICE_NAME`, `OTLP_ENDPOINT`,
  `RUST_LOG`.
- **Migrations.** Four numbered SQL pairs:
  `2026060400000001_create_providers`,
  `2026060400000002_create_courses` (courses, course_identifiers,
  course_links), `2026060400000003_create_course_instances`
  (course_instances, syllabus_sections),
  `2026060400000004_create_audit_and_review` (audit_log,
  course_match_scores, course_merge_records).
- **Container.** `Dockerfile` builds against the sibling
  `course-matcher` via the path dependency; debian:13-slim runtime
  base; `podman build` / `podman run` per the family-wide container
  switch (2026-06-03). `docker-compose.yml` brings up Postgres +
  service on host port `8084` (sidesteps person-service's `8080` so
  both can run side-by-side).
- **Docs.** `spec.md` §1–§18, `AGENTS.md` + `agents/{index,
  spec-driven-development, models, matching, restful, testing}.md`,
  `README.md`, `CLAUDE.md`, `index.md` with worked curl examples.

### Spec & roadmap

- Per spec §1.1 / §1.2, the Course Service deliberately models the
  abstract `Course` (template) separately from `CourseInstance`
  (offering). Multiple instances per course; instances may
  eventually reference event-service `Event` resources but ship
  inline for MVP.
- §13 task queue lists T-1 (scaffold) as complete; T-2..T-15 cover
  SeaORM entities, repositories, validation, search, matcher
  adapter, REST implementations, bridge tests, benchmarks, OpenAPI
  completion, and JWT auth.

### Cross-references

- Sibling matcher: [`../course-matcher-rust-crate/`](../course-matcher-rust-crate/) — embedded via Cargo path dependency.
- Front-end consumer: [`../course-front-end-with-svelte/`](../course-front-end-with-svelte/).
- Sibling services for reference: person, worker, place, thing, event.

### Validation

Skeleton compiles (`cargo check --bin course-service`). All handler
stubs return `501`. Unit tests cover model construction + serde
round-trip + `IdentifierType::is_deterministic`.
