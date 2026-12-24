# Changelog

All notable changes to this crate are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec/index.md](./spec/index.md), [README.md](./README.md), [AGENTS.md](./AGENTS.md).

## [Unreleased]

### Fixed — bulk jobs belong to their submitter

- With enforcement on, `GET /api/cases/bulk-jobs` lists the caller's own jobs, or
  every job for a caller the policy allows destructive actions, as the status of
  one job already did. Any reader used to see every job and its download link.
- An `Idempotency-Key` finds only the sender's own job. The same key from another
  caller used to return the first caller's job. Migration
  `2026122400000001_bulk_jobs_key_per_actor`.

### Fixed — erasure, merge, update and masking

- Erasing a case that is already deleted or merged away now destroys its stored
  payload. Before, the payload stayed and `payload_erased` was `false`.
- Erasure also clears the payload copies in the merge history, and a database
  error during the lookup is now an error, not a successful empty erasure.
- Merging a case into itself is refused (`422`) however its id is spelled. An
  upper-case copy of the same id used to retire the record.
- An update that races a delete or an erasure no longer writes onto the deleted record.
  It answers `404`, over REST and FHIR.
- Any `mask` obligation now masks. `mask:<group>` and a malformed `mask:`
  used to return the unmasked record.
- The audit trail and the merge history no longer show case payloads to a caller
  who may read the case only masked, or not at all: `snapshot` and
  `transferred` are `null`.
- `GET /api/cases/events/recent` no longer shows a caller the titles of cases it
  may not read. With `CASE_REQUIRE_AUTH` on, events about such a case, or one
  that is erased or gone, are left out, and `name` is blank where the caller may
  read the case only masked.
- An update or a delete, over REST and FHIR, now takes its record-level decision
  on the case as locked for the write. Before, a case closed just before the
  write could still be changed by a caller who may not change a closed case.
- A caller who may read a case only masked can no longer replace it: `PUT` over
  REST and FHIR is `403`, and a bulk import row is `forbidden`. Sending the
  masked view back used to wipe the case's subjects, identifiers, `same_as` and
  case number. A policy that masks on the write decision is refused too.
- A FHIR read, update or delete answers `500`, not `404`, when the database
  cannot look the case up.
- Bulk import refuses a row that would replace a case the submitter may not
  write, in a dry run too: `forbidden` in the error report. Bulk export leaves
  out a case the submitter may not read and masks one it may read only masked,
  `full` profile included. With `CASE_REQUIRE_AUTH` on, a job queued before
  this upgrade replaces no stored case and exports nothing: submit it again.
- A bulk export no longer puts the wrong `pid` on a case. One unreadable payload
  used to shift the `pid` of every row after it.
- A merge now reads both cases under its locks, so an edit that commits just
  before it is kept, and its history row commits with it: if that row cannot be
  written, nothing is merged.
- A delete that lost a race to another is `404`, over REST and FHIR, and is no
  longer reported twice. Linking a case that has just been deleted, or
  withdrawing an edge twice, is `404` too.
- Erasure now clears the case's title from the event outbox and the
  recent-events buffer, and the free-text `role` of its links and `reason` of
  its merges.
- Erasure now emits `unlinked` for each link it withdraws and `deleted` for a
  case that was live. Before, the link-graph kept showing the person as the
  subject of the case until its next reconciliation.

### Added — `also_held_by` on an erasure

- The answer to `POST /api/cases/{pid}/erase` lists the other cases that merges
  connect to this one and that are not themselves erased. They may still hold the
  same content. Erase each of them too: until then the erasure is not complete.

### Removed — an unused dependency

- `include_dir`, which nothing used.

### Changed — `axa` 0.25.0

- Upgraded to `axa` 0.25.0 and `axa-test` 0.16.0. TLS, database connections
  included, runs on `aws-lc-rs`.
- Fixed: the bulk-import route keeps its ten-minute limit. The path override it
  used would have matched nothing under 0.25.
- Fixed: a bulk job lost with its worker, which the queue now leaves
  `needs_review`, is marked `failed` instead of staying `running`. The queue adds
  `axa_queue.safe_to_repeat` itself at boot.

### Changed — `axa` 0.20 to 0.24 (AXA-24)

- Also `axa-test` 0.11 to 0.15. No source change was needed.
- Production now refuses to boot with a setting `axa` renamed
  (`DATABASE_URL`, `LOCO_ENV`, `BODY_LIMIT_BYTES`,
  `HEADER_READ_TIMEOUT_SECONDS`, `HTTP_CSP`); before, it was ignored.

### Changed (breaking) — a remote Fluvio broker needs TLS (BUS-4)

- Fluvio connections can now use mutual TLS: `CASE_FLUVIO_TLS_DOMAIN`,
  `_TLS_CA_FILE`, `_TLS_CERT_FILE` and `_TLS_KEY_FILE`. A broker that is not
  on loopback and has none is refused, and the relay does not start,
  unless `CASE_FLUVIO_ALLOW_INSECURE=true`. Before this, events always
  crossed the network in clear.

### Fixed — requests were not counted (AUD-M27)

- `http_requests_total` was declared and never incremented. It now updates on every answer.

### Added — batch deduplicate reaches the whole registry (AUD-M22)

- `deduplicate` takes `limit` and `after` and answers `next_after`, so
  successive calls take every record as a probe; before, records past the
  first 1,000 were never probes.

### Fixed — request-path index writes run off the runtime (AUD-M21)

- Indexing after a create, update, delete, merge or erasure waited for the
  writer lock and committed on a runtime thread. It now runs on the blocking
  pool, and the response still waits for it.

### Fixed — a merge moves cross-service links to the survivor (AUD-M24)

- The merged case's links stayed on the retired record, so the survivor
  did not list them and erasing it did not withdraw them. They now move in
  the merge transaction. Where the survivor already holds the same link, the
  other is withdrawn. Links stranded by earlier merges are not repaired.

### Fixed — `merged` events name the retired record (AUD-G11)

- The `merged` event had no `merged_from`. The link-graph aggregator
  refused it as invalid and kept it in `dead_letters`, so it never moved the
  merged record's edges. The field is now set. Events published before this
  change are not repaired.

### Added — `deduplicate` says what it covered (AUD-M19)

- The response has `all_records_scanned` and `all_pairs_compared`. A scan
  reads only part of a large registry, and nothing said so before. The
  coverage itself is unchanged.

### Added — search catch-up (AUD-G9)

- Each replica now catches its search index up with writes made elsewhere or
  missed here, erasures included. New migration, four `case_search_*` metrics,
  `CASE_SEARCH_SYNC_INTERVAL_MS` and `CASE_SEARCH_SYNC_BATCH_SIZE`. The first
  start after upgrading reads every case once. The index write runs off the
  async runtime.

### Fixed — default event topic (AUD-G13)

- The default topic is now `mxi-case-events`; Fluvio refuses the dots used
  before, so the real-broker relay could not publish with the default.

### Fixed — duplicates missed among namesakes

- With more than 200 search candidates, a case sharing the exact title
  of a new one could be left out and the duplicate not flagged. Every case
  with that title is now compared too, up to 1,000, in
  duplicate check, batch deduplication and bulk import (AUD-M15). New index migration `2026120500000001`.

### Added — outbox metrics

- `/metrics.prom` now reports the event outbox backlog, the age of the next
  row to send, whether that read worked, and failed sends
  (`case_outbox_*`, AUD-M6).

### Changed — outbound TLS prefers post-quantum key exchange

- TLS now uses `rustls` on `aws-lc-rs` with `prefer-post-quantum`, so the
  hybrid `X25519MLKEM768` is offered first; a peer without it still gets a
  classical group. PostgreSQL connections are **not** covered:
  `sqlx` still takes `ring`. See
  [post-quantum cryptography](../../spec/post-quantum-cryptography/main-x-service.md). Test: `tests/post_quantum_tls.rs`.

### Added — bulk import/export and relay drain tests

- `tests/requests/bulk.rs`, the crate's first bulk request tests (bulk
  handlers were 45% covered with the DB suite):
  - a keyed row creates once and the identical file upserts, so re-running
    an import never duplicates;
  - JSONL and CSV imports come back out of export; the default (masked)
    export carries titles but no case numbers, and `full` carries both;
  - a missing file, an unknown masking profile and an unknown format are
    `400`; a dry run writes nothing; a repeated `Idempotency-Key` is the
    same job; unknown and wrong-kind job ids are `404`.
- `tests/requests/fhir.rs`: the `CapabilityStatement`; a `Task` create →
  read → search → update → delete → `404 not-found`; a non-JSON body is
  `400 structure` on create and update, a `Task` with no description `400
  invalid`, and an unknown id `404` on read, update and delete. The FHIR
  controller was 61% covered.
- `audit_checkpoint_is_honoured_and_alterations_are_named`: a fresh
  checkpoint is honoured; altered copies get `rows_deleted`,
  `head_changed` and `anchor_missing` without the shared chain being
  touched; a checkpoint MAC this service cannot read is
  `checkpoint_unverifiable`.
- `tests/relay_drain.rs`: a failing sink publishes nothing, a working one
  stamps `published_at` without resending, and the retention purge removes
  published rows; no broker needed.

### Fixed — FHIR writes take the record-level decision and validation (SEC-G10)

- `PUT` and `DELETE /fhir/Task/{id}` skipped the record-level ABAC check
  the native writes run on the stored case, so a `resource.*` policy was
  bypassed through FHIR; FHIR create and update also skipped validation,
  including the SEC-M1 input-size caps. Both now match the native surface,
  answering with an `OperationOutcome` (`403`, or `422` `processing` with
  one issue per problem).

### Security — masked readers cannot search on hidden values (CS-FH1)

- A caller who reads a case only masked could learn a hidden identifier
  or subject from whether a search returned the case. FHIR search now
  matches against the masked form for such a caller, and REST exact
  search keeps such a hit only when every query token occurs in a field
  the masked view keeps. Nothing changes with `CASE_REQUIRE_AUTH` off or
  for a caller with no `mask` obligation.

### Changed — review queue paging (CS-RQ1)

- `GET /api/cases/review-queue` pages by signed cursor: `?limit=&cursor=`
  and `Link: rel="next"` while more follow, like `GET /api/cases`. A
  `limit` above 500 is a `422` where it used to be clamped to 500, so a
  queue longer than 500 can now be read to its end. `total` counts the
  page, as before.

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
- The bulk import route takes `body_limit(post(handler), bytes)`, which now
  binds a handler that reads the body itself as well as the extractors.
- The image's `HEALTHCHECK` uses `/_health/live`.

### Changed — axa 0.10

- `axa` 0.9 → 0.10. Its `testing` feature is gone: the test helpers come from
  the new `axa-test` 0.1 dev-dependency, imported as `axa_test::prelude` or
  `axa_test::TestServer`. Test code only; nothing at run time changes.

### Added — match evidence

- Match evidence (`agents/share/match-evidence.md`) on every match
  result: `check-duplicates` hits carry `evidence`, the `/match`
  `MatchResult` carries it, and `review_queue` stores it in a new
  nullable `evidence` JSONB column (migration
  `2026110900000014_review_queue_evidence`), written by the batch
  `deduplicate` and by the bulk import's keyless-duplicate path, and
  returned by `GET /api/cases/review-queue`. Older rows stay `null`.
- Title value frequencies for the evidence (`src/frequencies.rs`):
  counted from active cases, `NoFrequencies` below 1 000 records, a
  lazily rebuilt 10-minute cache for `check-duplicates` and import, the
  scan's own cases for `deduplicate`.

### Changed — auto-merge gate

- `POST /api/cases/deduplicate` takes `auto_merge_threshold` (default
  `0.95`) and marks a pair `automerged` only when its score reaches it
  **and** its evidence is `proven`. `consistent` and `contradicted`
  pairs stay `pending` whatever their score. Before, no pair was ever
  marked; a pair sharing a docket is now `automerged` (a mark: nothing
  is merged).

### Security

- Evidence on a case the caller may read only masked, or not at all, is
  reduced to `weight_bits`, `fields_compared` and `strength`: its
  `contradictions` and `components` would otherwise say that the hidden
  case holds a docket, or that its subjects were compared.

### Fixed

- The outbox relay's ack stamps `published_at` from this process's clock,
  the clock `purge_published` builds its retention cutoff on. It took
  Postgres `CURRENT_TIMESTAMP`, so drift between the two clocks purged
  delivered rows early or kept them late by the drift.

- Lost-job reconcile (`mark_lost`) measures its 15-minute grace on this
  process's clock, the clock that stamps `bulk_jobs.updated_at`. It
  compared with Postgres `now()`, so an application clock 15 minutes or
  more behind the database's failed a queued job on the next sweep while
  it might still be enqueued, and one ahead left a lost job `queued` or
  `running` for longer than the grace.

### Changed — axa 0.9

- axa 0.9.0 and its `axa-worker` 0.2.0. On boot `Queue::connect` now also
  creates `axa_job_acts`, an insert-only record of a person cancelling,
  retrying or releasing a job, with triggers that refuse `UPDATE`, `DELETE`
  and `TRUNCATE`. This service never cancels or retries a queue job, so
  nothing writes to it yet. A test that empties the queue's tables must drop
  `axa_job_acts` rather than truncate it.

### Fixed

- **Merge locks both cases under both transports** (repo `tasks.md`
  CS-M1). The SEC-B5 `FOR UPDATE` lock on survivor and duplicate was
  taken only under the `outbox` transport, and only the duplicate was
  re-checked, so under the default `memory` transport two concurrent
  merges could interleave and fold a retired case into a survivor. The
  merge now locks both rows in pid order in one transaction under either
  transport, re-checks both are active, and answers `404` writing nothing
  if either is gone. Two DB tests, one with a second connection holding
  the duplicate's lock, failed before.

- **Erasure removes the case from the search index** (repo `tasks.md`
  CS-E1). Soft delete and merge de-indexed a retired case, but erasure did
  not, so the erased title, subjects and identifiers stayed in the
  Tantivy index on disk. Search answers resolve against the tombstoned row
  and never returned them, but the data was still held. It is removed
  after the erasure commits, and a DB test checks the index directly.

- **GDPR erasure is atomic** (spec §13 CS-G1). `POST
  /api/cases/{pid}/erase` ran its four steps (tombstone, link sweep,
  audit redaction, chained `erased` row) on one connection with no
  transaction, so a failure part-way left a subject half erased. They
  now commit or roll back together, and each step's effect is unchanged.
  The `erased` row is the last statement inside the transaction, after
  the chain's advisory lock is taken on it, so it commits only with the
  erasure it records and a failure leaves the chain as it was. A DB test
  makes the last step fail and checks nothing changed, then that a retry
  erases fully; it failed before.
- **`db truncate` clears `event_outbox`, `bulk_jobs` and
  `review_queue`** (spec §13 CS-T1), so a truncated database no longer
  holds unsent events, jobs and review pairs for records it does not
  have. A DB test seeds each and checks every table is empty; it failed
  before.
- **Concurrent bulk imports of one stable key make one row** (repo
  `tasks.md` SEC-B3). The per-row upsert took no lock, so two imports of
  the same `(agency_id, case_number)` or `pid` could both miss in the
  lookup and both insert. It now takes
  `pg_advisory_xact_lock(hashtext('case' || ':' || key))` on its own
  transaction before the lookup, and writes on that transaction through
  the new `streaming::create_on` / `update_on`; under the `outbox`
  transport the outbox and audit rows commit with it, under the lock.
  `create_and_emit` / `update_and_emit` are now those two on a
  transaction of their own; the memory-transport event, best-effort
  audit row and index update follow the commit
  (`streaming::AfterCommit`). `models::cases::find_by_pid` takes an
  `axa::sqlx::Db`. A DB test holds the first upsert open, waits until
  Postgres shows the second blocked on the lock, then checks one row;
  with the lock removed it fails with two. DB-gated suite 69 → 70.

### Changed — SeaORM replaced by sqlx

- **Persistence is sqlx with no ORM** (spec §10, §13 CASE-SQLX;
  `spec/tech-stack/index.md` §5). All SQL is in `src/models/`, as 63
  `query!` / `query_as!` / `query_scalar!` literals checked at compile
  time against the committed `.sqlx/`; there is no dynamic SQL and no
  `ci/sql-allowlist.txt` entry. The SeaORM `_entities/` are plain row
  structs. SQL that lived outside `src/models/` (the merge lock in
  `streaming.rs`, the erasure writes, the checkpoint reads, the relay's
  retention purge, the lost-job reconcile `UPDATE`, the MAC re-sign
  walks, the reindex and seed counts, `App::truncate`) moved into it.
- **The `migration/` crate is removed.** Its thirteen migrations were
  SeaORM schema-builder Rust; they are now plain SQL in sqlx's flat
  `migrations/<version>_<name>.up.sql` / `.down.sql` layout (versions
  `2022010100000001` … `2026080300000013`, same order), embedded by
  `sqlx::migrate!` and recorded in `_sqlx_migrations` instead of
  `seaql_migrations`. The resulting schema is identical (`pg_dump
  --schema-only` diff). A database migrated by the old code has no
  `_sqlx_migrations`, so sqlx would try to re-create its tables; there
  is no deployed data, so recreate it.
- `axa` takes its `sqlx` feature instead of `sea-orm`, so `ctx.db` is a
  `sqlx::PgPool`; `sea-orm` and `sea-orm-migration` are gone from the
  tree (386 → 349 unique normal dependencies). `chrono` now names its
  own `serde` feature, which SeaORM used to turn on. The SOUP register
  lists `sqlx` in place of `sea-orm` and `migration`.
- Compliance controls are unchanged statement for statement: the audit
  chain append still takes `pg_advisory_xact_lock`, reads both heads and
  inserts with a writer-stamped microsecond `created_at` (now all on one
  connection); redaction, record digests, MACs, checkpoints, the merge's
  `FOR UPDATE` lock, the relay's `FOR UPDATE SKIP LOCKED`, and the
  `entity_links` `ON CONFLICT` upsert behave as before.
- Library API: `models::ModelError` / `ModelResult` replace axa's
  SeaORM-only ones and convert into the same `axa::Error` (missing row
  `404`, unique violation `409`, other database errors `500`). Write
  helpers take an `axa::sqlx::Db` (pool or `&mut *txn`) instead of a
  `ConnectionTrait`; `update_data` and `soft_delete` are methods on the
  row types rather than on a SeaORM `ActiveModel`; `erasure::erase` and
  `erase_audit_only` take a `&mut PgConnection`. An update or soft delete
  that hits no row is still a `500` (sqlx `RowNotFound` where SeaORM said
  `RecordNotUpdated`). Row timestamps stay `DateTime<FixedOffset>`, so
  every endpoint that serializes a row is unchanged.
- `db status` prints one tab-separated line per migration to stdout
  (SeaORM logged it). `db reset` and the test boot recreate the schema
  with `axa::sqlx::dangerously_recreate` in place of SeaORM's `fresh`.
- `database.enable_logging` no longer reaches the driver: SeaORM passed
  it to `sqlx_logging`, while a plain sqlx pool logs each statement at
  `DEBUG` (target `sqlx::query`) and a slow one at `WARN`. A database
  error's text is sqlx's rather than SeaORM's wrapper (it is logged,
  never sent).
- `[profile.release.build-override] strip = false`: with stripping
  reaching proc macros, macOS refuses to load the stripped
  `sqlx-macros` dylib and a release build fails. The Dockerfile copies
  `migrations/` and `.sqlx/` and builds with `SQLX_OFFLINE=true`; the
  crate-local CI drops its `migration` clippy job.

### Added

- **INT-V1 test `a_written_record_verifies`** (DB-gated): a created,
  updated and merged record (survivor and soft-deleted duplicate) all
  verify at `/api/cases/records/verify`, and a title edited in SQL is
  flagged. It passes on the SeaORM code too: case was not affected by
  the INT-V1 defect (spec §13 CASE-SQLX). DB suite 65 → 66.

### Changed

- **`GET /api/cases` and `GET /api/cases/search` page by signed cursor**
  (`axa::cursor_pagination`, axa's `cursor-pagination` feature), replacing
  offset paging. `?limit=` keeps its defaults (100 list, 50 search) and
  maximum (500); `?offset=` is gone, and the next page comes from the
  `Link: rel="next"` header, which is absent on the last page. **No
  `X-Total-Count`, `X-Limit` or `X-Offset` any more**, so `count` and
  `search_count` are removed from the model. A `limit` of `0`, not a
  number, or above 500 is now a `422` rather than clamped or defaulted,
  and so is a cursor this service did not sign for the query; the
  `offset_too_large` `400` is gone, since a position can only come from
  a signed cursor. "More follow" is decided on the fetched batch (index
  hits, for search, before they resolve) and before SEC-G3 concealment,
  so neither a deleted hit nor a concealed row ends the walk.
- New `CURSOR_KEY` (at least 32 bytes) signs cursors: required in
  production, random per process elsewhere (`src/cursor_key.rs`). Adds
  `getrandom` as a direct dependency (SOUP register updated).

- Paging comes from `axa::pagination` (axa's `pagination` feature), and the
  title search's `LIKE` escaping from `axa::pagination::escape_like`. The
  crate's own page struct, offset check and header helper are gone. The
  defaults, maxima, `X-Total-Count` / `X-Limit` / `X-Offset` headers and
  the `offset_too_large` `400` are unchanged. **An unparseable `limit` or
  `offset` now falls back to the default**, as `agents/share/restful.md`
  says, where it was a `400`.

### Changed

- The seed task runs only in development or test
  (`Task::development_only`). axa refuses it anywhere else, so made-up
  records cannot reach a real database.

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

### Changed

- **OTLP export comes from `axa::opentelemetry`** (axa's `opentelemetry`
  feature). `src/observability.rs` and its direct `opentelemetry*` and
  `tracing-opentelemetry` dependencies are gone. `App::init_logger` starts
  export, `App::with_telemetry` layers the request metric and `traceparent`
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

### Security

- **`/api/compliance/sbom` needs a verified caller,** even with `CASE_REQUIRE_AUTH` off.

### Fixed

- **The test suite no longer writes to `data/search-index`.** Isolation was
  opt-in per test, and the first test to touch the engine pins its path for the
  whole process, so one test without it put every later test on the default
  directory. Stale documents from earlier runs then used up the result cap, and
  search tests failed with no hits from the second or third run on. Every test
  target now uses a temporary directory.

- **Lost bulk jobs now reach `failed`.** When axa gave up on a job, `axa_queue`
  said `failed` but `bulk_jobs` stayed `queued` or `running` for ever, because
  the worker that would have updated it was the thing that died. A worker
  process now reconciles the two at start and every five minutes.

- **Bulk jobs now run in production.** The image starts with `start --all`.
  Nothing ran a worker before, so a production import was accepted and then sat
  in `queued` forever.
- **Imports over 2 MB work.** The route advertised a 64 MB limit, but the
  service-wide 2 MB body limit refused larger files first. The import route now
  has its own limit, and a 10-minute timeout.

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

`keycloak` cargo feature (off by default): the blanket guard and the
`AuthUser` / `MaybeAuthUser` extractors also accept an
`Authorization: Bearer <Keycloak access token>`, verified by
`authentication-verifier`'s `keycloak` module and mapped onto the same
`Claims`, so ABAC, masking and audit are unchanged. Configured by
`CASE_KEYCLOAK_URL` / `_REALM` / `_AUDIENCES` / `_ROLE_MAP[_FILE]` /
`_REQUIRE_VERIFIED_EMAIL`; unset URL ⇒ off; a malformed configuration logs
an error and leaves Keycloak off (fail-closed, service still boots). A token
beginning `v4.` is a PASETO; anything else is offered to Keycloak. An
unmapped Keycloak role grants nothing. New `auth::request_claims` and
`auth::enforce_request` (async) are what the middleware and extractors use;
the sync `enforce` / `bearer_claims` remain for the PASETO tests.

PASETO verification (`Verifier`, the boot key fetch, the rotation refresh)
moved behind the `paseto` feature, **on by default**, so a default build is
unchanged. `--no-default-features --features keycloak` builds a service with
no PASETO code. New `tests/keycloak_guard.rs` (DB-free) pushes real RS256
Keycloak-shaped tokens, served by a local OIDC provider
(`authentication_verifier::test_idp`), through the real guard: editor may
read/write but not delete/merge, admin may, unmapped roles are read-only,
expired / wrong-audience / garbage / PASETO-shaped-junk are 401. See
`agents/share/runbooks/keycloak-sso.md`.

### Fixed — two container-boot defects, found rolling the T-28o runbook exercise here (2026-09-07)

Same two defects found writing
[`agents/share/runbooks/first-deployment.md`](../../agents/share/runbooks/first-deployment.md)
against project-portfolio-management-service, confirmed to affect this
crate too and fixed the same way: (1) `config/production.yaml`'s dead
loco JWT `auth:` block (`secret: {{ get_env(name="JWT_SECRET") }}`, no
`default`) crashed boot with the env var unset, for a value this crate
reads nowhere (`loco-rs` built without the `auth` feature; PASETO,
never JWT) — removed entirely (`Config.auth` is `Option<Auth>`). (2)
`Dockerfile` never `COPY`'d `benches/`, and this crate's `Cargo.toml`
declares `[[bench]] name = "service_bench"` — Cargo refuses to parse
the manifest at all without that path present, even for a `--bin`-only
build. Both fixed and re-verified: `podman build` from the repo root,
`db migrate` + `start` against a real Postgres, `GET /_health` → `200`.

### Added — batch `POST /api/cases/deduplicate` endpoint (T-7)

`src/auth.rs::DESTRUCTIVE_POST_SUFFIXES` has listed `/deduplicate` as a
destructive-action path since ABAC landed, but no handler existed
behind it. Added `deduplicate` to `src/controllers/cases.rs`: it loads
up to `CHECK_DUPLICATES_SCAN_CAP` (1000, previously a dead constant
kept only for a unit test) active cases as scan seeds, and for each
seed asks the search index for its own blocked candidates — the same
fuzzy-title/exact-identifier/phonetic routes `check-duplicates` already
uses — rather than comparing every pair, so the batch scan doesn't
reintroduce the O(n²) scale cliff Tantivy blocking was built to remove
(T-6). Hits are persisted through the existing `review_queue::upsert`
at `provenance = "operator"`, composing directly with T-8's
`GET /review-queue` / `POST /review-queue/{id}/decision` endpoints.
New DB-gated test `tests/requests/cases.rs::
deduplicate_finds_and_queues_a_stored_pair` proves the full round trip
against a real Postgres, including that a re-scan upserts rather than
duplicates. See spec/index.md T-7.

### Fixed — doc drift: stale "check-duplicates has no search-backed blocking yet" comment (2026-09-06)

`CHECK_DUPLICATES_SCAN_CAP`'s doc comment (`src/controllers/cases.rs`)
and `fhir.rs`'s `FHIR_SEARCH_SCAN_CAP` cross-reference still described
`check-duplicates` as an in-memory scan with "no search-backed
candidate blocking yet" — true when spec §13 T-6 was still open, not
true since T-6's search-blocked-candidates rollout landed (the
`check_duplicates` handler's own doc comment already said so
correctly; only the constant's comment and the FHIR cross-reference
had drifted). Confirmed by reading `check_duplicates`: it blocks on
`crate::search::engine().candidates(...)`, never scans. The constant
is no longer read by any handler — kept only because a unit test pins
its historical value. No behaviour change.

### Added — expose the stored review queue over the API (T-8)

`src/models/review_queue.rs` already had `upsert`/`list`/`decide`
helpers (added for the BLK-5 bulk-import pipeline, which routes a
keyless import row's likely duplicate here with `provenance =
"import"`), but nothing called `list`/`decide` from a controller — a
row routed to review was invisible over the API. Added
`GET /api/cases/review-queue[?status=&limit=]` and
`POST /api/cases/review-queue/{id}/decision`, ported from
organization-service's identical surface: an unknown `status` filter is
`422`, a decision is first-writer-wins in SQL (only a `pending` item can
be decided; an already-decided item is `422`, an unknown id `404`), and
each decision writes a `review_decision` audit row (best-effort). There
is no batch-scan endpoint yet (`/deduplicate`, T-7); these two endpoints
only surface rows a bulk import (or a future T-7) already wrote. New
DB-gated request tests (`tests/requests/review_queue.rs`) seed a row
directly through the model layer and exercise both endpoints. See
spec/index.md T-8.

### Security — `subject_of` link read denial is `404`, not `403` (T-9)

`src/controllers/links.rs`'s single-case link endpoints
(`/api/cases/{pid}/links*`) previously mapped a record-level policy
denial to `403`, which itself discloses that a `subject_of` edge exists
on the case — the later family precedent (care-pathway's `continues_as`,
`agents/share/cross-service-linking.md` §10.2) established that a
high-sensitivity link's denial must be `404` instead, indistinguishable
from "no such edge". Split `record_rejection` (now folds `403` → `404`
for the single-case endpoints) from a new `bulk_rejection` (unchanged
plain `403`/`401`, for the bulk reconciliation pull, which is not
scoped to one case's existence). The case record endpoint itself
(`controllers/cases.rs`) is unaffected and still returns `403`. New
DB-free unit tests plus a DB-gated `tests/links_masking.rs`. See
spec/index.md §10.1/§12.1/§13 T-9.

### Added

- Real OpenTelemetry OTLP export (`src/observability.rs`, repo
  `tasks.md` PRO-H12 slice 6 of 7): a `tracing-opentelemetry` bridge
  over an OTLP/gRPC span exporter, plus an OTLP/gRPC metric exporter
  feeding an `http.server.request.duration` histogram. On by default
  at `OTLP_ENDPOINT` (default `http://localhost:4317`); set it to the
  empty string to disable export and keep only local logging. Ported
  from care-pathway-service's slice 5; confirmed rather than assumed
  that this crate, like care-pathway's, has exactly one
  router-construction surface, so `trace_mw` is layered once in
  `after_routes`. Proved end to end against a real in-process OTLP/gRPC
  collector (`tests/otlp_export.rs`, `tests/otlp_middleware.rs`), not
  merely against in-process SDK state.




### Added — TSV bulk import/export, and fuzzed row decoders

`BulkFormat` gains `Tsv`, accepted on the same `format` field as `jsonl`
and `csv` for both import and export.

TSV is CSV with a different delimiter, so it **shares the codec** rather
than forking it: `csv::encode`/`decode` take a `delimiter: u8`, and
`BulkFormat::delimiter()` is the single place that decides which byte a
format uses. A second place to decide it would be a second place for the
two to drift.

The delimiter is **passed in, never sniffed**. Reading CSV as TSV
resolves no column and reconstructs the row from nothing — which for this
entity surfaces as a per-row parse error, and for an all-optional entity
would be a silently empty record. Pinned by a test that asserts the data
is not recovered either way.

Also added: a `bulk_decoders` cargo-fuzz target driving `csv::decode`
under **both** delimiters plus the JSONL split/parse path over arbitrary
bytes. A bulk import is the one path that takes a whole file from a
caller, so its decoders are the outermost parser in the service. The
target pins never-panic, decode determinism, and the §7 per-row error
contract — a malformed row must not abort the load, because the good rows
are promised to commit.

### Added — cargo-fuzz harness for the request-path logic (FUZZ-2)

A `fuzz/` [`cargo-fuzz`](https://rust-fuzz.github.io/book/) crate with
three coverage-guided libFuzzer targets. Until now the harnesses covered
only the dependency-light libraries; the services had none, despite
carrying the surface that actually faces the network.

- **`validate_json`** — the real request path: arbitrary bytes →
  `serde_json` → `Case` → `validation::problems`. Never-panic,
  deterministic, and a **bounded problem report**.
- **`validate_built`** — the validator driven directly, building the
  `Case` from raw bytes so the fuzzer controls array cardinality and
  entry contents without first having to learn JSON. A run of NUL bytes
  becomes a run of blank entries — the exact SEC-M8 shape.
- **`merge_cases`** — the merge fold over two arbitrary payloads:
  never-panic; the survivor keeps its `title`; deterministic; and
  **absorbing**, so a retried merge cannot inflate the record.

The sub-crate declares an empty `[workspace]` table: this crate is a
workspace root, so `fuzz/` would otherwise be pulled in as a member, and
a cargo-fuzz build needs its own sanitizer flags and lockfile. Nightly
only, so it is exempt from the repo MSRV. See
[`fuzz/README.md`](./fuzz/README.md).

### Changed — the SEC-M8 per-entry cap is now a named `inspected()` helper

No behaviour change. The inline `.take(MAX_ARRAY_LEN)` this crate landed
first has become the same `inspected()` helper the other three services
adopted in the SEC-M8b roll-out, so all four read alike and a per-entry
loop added without the cap is visibly different from the ones with it.

### Fixed — the search index built a new Tantivy writer on every write

`SearchEngine::index_case` (and `delete_*` / `clear`) called
`self.index.writer(WRITER_HEAP_MB)` per call. Tantivy's `IndexWriter`
allocates its whole 50 MB arena and spawns merge threads on
construction, so **every create, update, merge, and soft-delete paid
that setup synchronously**, on the request path. Measured at ~155 ms per
indexed document against a fresh index; holding one writer for the
process brings it to ~78 ms, the remainder being the durable commit and
reader reload that indexing-on-write inherently costs.

It was also a concurrency hazard, not only a slow one: an `IndexWriter`
holds the index directory's exclusive lock, so taking and releasing it
per call left two simultaneous writes able to collide on it. One owner
for the process cannot.

The engine now holds a `Mutex<IndexWriter>` created in `new()`. A
poisoned lock recovers the guard rather than failing for ever — the only
operations held across it are `delete_term` / `add_document` / `commit`,
and a permanently dead index would be the worse outcome.

Found by the new benchmark, which is the point of having one.

### Fixed — an over-long array produced one problem string per entry

`validation::problems` reported the array-cardinality violation once and
then still walked every entry, so a payload with ten thousand blank
`subjects` came back with ten thousand problem strings — which the
controller joins into a single `422` body. A small request bought a
large response.

Each per-entry loop is now `.take(MAX_ARRAY_LEN)`. The cardinality
problem alone already rejects the payload, so inspecting the tail
decides nothing; bounding the **report** is part of the same
input-bounding rule (SEC-M1) as bounding the work. Pinned by a test.

Surfaced by the new `validation/oversized_arrays` benchmark. The same
pattern exists in the organization, care-pathway, and portfolio
services — see the repository `tasks.md`; case is the reference here, as
it was for record-level ABAC.

### Added — Criterion benchmarks

- `benches/service_bench.rs`, covering the CPU-bound halves of a request
  — the part a database benchmark hides behind I/O. Three groups:
  **validation** (every create and update pays it; the `oversized_arrays`
  case exercises the SEC-M1 input caps, because rejecting an abusive
  payload has to be cheap or the caps are not doing their job),
  **merge** (a whole-record fold, with a scaling case showing the cost
  sits in the collections it unions), and **search** (indexing one
  document — what every write pays synchronously — plus exact / fuzzy /
  phonetic retrieval and the `candidates` blocking query a duplicate
  check actually calls, against a populated index). Case's SOUP register gained the `criterion` annotation — its own IEC 62304 §8.1.2 gate caught the unannotated dependency, as designed.
- `criterion` is a new dev-dependency; test-only, so it is not in any
  release artefact.

### Added — declared MSRV (Rust 1.96)

- `Cargo.toml` now declares `rust-version = "1.96"`, the repository's
  **current stable minus two** floor
  (`spec/rust-msrv-n-minus-2/index.md`). Sourced from `ci/msrv.txt` and
  enforced by `scripts/ci-check.sh msrv`, which asserts the declared
  value matches that file and then compiles the crate — `--all-targets`,
  so benches and tests count — against the 1.96 toolchain. Behaviour is
  unchanged; what changes is that the floor is now a checked claim
  rather than an unstated assumption. *(Corrected 2026-09-06: this entry
  originally said 1.95 / N-3, matching the policy at the time it was
  written; the repository-wide MSRV policy has since tightened to N-2,
  and `Cargo.toml` already declares 1.96 — this entry is edited in place,
  since it was still `[Unreleased]`, rather than left to misstate the
  crate's actual floor.)*

## [0.2.0] - 2026-08-05
### Added — `seed_examples` CLI task (EX-4, 2026-08-04)

`cargo loco task seed_examples` loads the repository's shared demo
fixture (`examples/data/cases.jsonl`, 10 rows) into the `cases` table,
for the tutorials (`tasks.md` EX-4). Inserts via the **model-layer
create** (`models::cases::Model::create`) rather than
`POST /api/cases`, so the same seed path as person and organization,
and no audit row or event is written by the seed itself. Refuses to
insert into a non-empty `cases` table (prints a message and exits
cleanly), so a second run is a no-op rather than a duplicate load. The
`subject_of` links to person records documented in
`examples/data/case-subject-links.md` are **not** created by this task
(the case pids are not knowable until after it runs) — see that file
for the follow-up `POST /api/cases/{pid}/links` calls. New
`src/tasks/seed_examples.rs` (`parse_fixture` reuses
`bulk::jsonl::parse_line`, `seed`, `SeedExamples`); DB-free unit tests
parse the real fixture; a DB-gated `tests/seed_examples_db.rs` proves
a first run seeds all 10 rows and a second run changes nothing.

### Added — Durable event bus, real-broker sink (BUS-1, 2026-08-03)

`FluvioSink` (`src/relay.rs`) — the Phase-3 relay's real-broker
`EventSink`, behind this crate's own `fluvio` Cargo feature (off by
default; `fluvio` 0.50). One producer per topic, partitioned by record
`pid` per `agents/share/event-bus.md` §7. New env vars:
`CASE_FLUVIO_ENDPOINT` (unset ⇒ unchanged `LoggingSink` default) and
`CASE_EVENT_TOPIC` (default `mxi.case.events`). An endpoint configured
without the `fluvio` feature refuses to start the relay rather than
silently falling back to `LoggingSink` — that fallback would mark
outbox rows `published_at` without ever reaching the broker the
operator asked for. `compose.fluvio.yaml` + `Dockerfile.fluvio-cli`
provision a local SC+SPU broker for opt-in manual runs (not part of
any automated CI stage); `tests/fluvio_relay.rs` is a
feature-gated, `#[ignore]`d live-broker round-trip, verified by
compiling under `--features fluvio` rather than an actual execution
(no broker is stood up in this repo's CI). SOUP register updated.

### Added — Bulk import/export, JSONL + CSV (BLK-5, 2026-08-03)

Rolls out the family-wide async, job-based bulk import/export contract
(`agents/share/bulk-import-export.md`) onto this crate's loco-idiomatic
layout, porting the shape of the person service's `src/bulk/` (the
family reference implementation). Scoped to what BLK-5 depends on
(BLK-1/BLK-2, CSV + review-routing) — no Parquet, no S3.

- New `src/bulk/` module: `mod.rs` (`BulkKind`/`BulkFormat`/
  `JobStatus`/`MaskingProfile`), `row.rs` (`BulkCaseRow` — the bulk wire
  envelope pairing `case_matcher::Case`, which carries no `pid` field of
  its own, with a genuinely optional out-of-band `pid`), `stable_key.rs`
  (agency-scoped `(agency_id, case_number)` → `pid`; no third,
  deterministic-identifier tier), `columns.rs` + `csv.rs` (CSV
  flattening; `case_type`/`status`/`priority` are JSON-encoded, not
  scalar, because each carries a data-bearing `Custom(String)` variant),
  `jsonl.rs`, `error_report.rs`, `store.rs` (an **async**
  `ArtifactStore` trait — care-pathway's shape, not person's original
  sync one — local-filesystem only in this rollout), `pipeline.rs` (the
  testable `process_import_job`/`process_export_job` core), `worker.rs`
  (`BulkJobWorker`, a loco `BackgroundWorker`), `handlers.rs` (the five
  REST endpoints).
- New tables: `review_queue` (new to this crate — case had none before;
  `provenance` in the initial schema) and `bulk_jobs`
  (`migration/src/m20260803_000012_review_queue.rs`,
  `m20260803_000013_bulk_jobs.rs`; `src/models/review_queue.rs`,
  `src/models/bulk_jobs.rs`, `src/models/_entities/bulk_jobs.rs`).
- New `CaseModel::find_by_agency_case_number` (`src/models/cases.rs`) —
  a JSONB `data->>'agency_id' = $1 AND data->>'case_number' = $2` lookup
  via `Expr::cust_with_values`. **Postgres note recorded for future
  readers:** `cust_with_values` needs literal `$1`/`$2` placeholders for
  Postgres, not the generic `?` its own doc examples use for MySQL/
  SQLite — and two separate `.filter(cust_with_values(...))` calls each
  privately numbered `$1` render as competing `$1`s in one query
  (binding only the first value, silently), so both conditions are one
  `cust_with_values` call.
- `POST /api/cases/import` is a declared destructive named POST —
  `auth::DESTRUCTIVE_POST_SUFFIXES` already listed `/import`, written
  ahead of this rollout in anticipation of it.
- Export governance: the default `masked` profile reuses the existing
  `controllers::cases::mask_case` (not a new redaction rule); `full`
  requires `Action::Destructive` authorisation checked synchronously at
  submission; every export is audited unconditionally via
  `models::audit_logs::Model::record` and the audit write **gates
  delivery** (SEC-B8) — a failed audit write fails the whole job.
- Added `csv = "1"` dependency (`compliance/soup.tsv` updated).
- **Documented, not built:** true concurrent-importer race safety
  (SEC-B3 — this rollout gives sequential idempotency only, since
  `streaming::create_and_emit`/`update_and_emit` own their own
  transaction with no hook for an externally-held advisory lock without
  duplicating their event/audit/index logic); per-row record-level ABAC
  inside the async export worker (no live bearer token to evaluate
  against — matches the person reference implementation's own gap); the
  S3 artifact-store backend (`ArtifactStore` is async specifically so
  this is additive later). See `spec/index.md` §8.7 and §16.
- Tests: DB-gated (`src/bulk/pipeline.rs::db_tests`,
  `src/models/bulk_jobs.rs::db_tests`) covering idempotent re-import on
  the `(agency_id, case_number)` key, a keyless-duplicate row creating
  *and* queuing a review pair with `provenance = "import"`, CSV and
  JSONL import/export round-trips, masked-vs-full export, and
  SEC-B9 idempotency-key dedupe; DB-free unit tests throughout `src/bulk/`.

### Added — Privacy: masked view + GDPR export (2026-08-02)

Repo tasks.md P-3. Narrower than P-1 (organization) and P-2
(care-pathway): case already honoured the ABAC `mask` **obligation** on
`GET /{pid}` via `mask_case`, landed earlier with the record-level ABAC
work. What was missing was the always-redacted view and the export
envelope.

- `GET /api/cases/{pid}/masked` — the always-masked view (`mask_case`),
  regardless of the caller's policy.
- `GET /api/cases/{pid}/export` — the GDPR right-of-access envelope
  (`export_case`, new, beside `mask_case` in `controllers/cases.rs`):
  `{entity, pid, exported_at, masked, record, note}`. Masked when the
  record-level ABAC decision carries the `mask` obligation.
- The export is audited via `disclosure::action::EXPORT` — a constant
  already declared in `disclosure.rs`'s action vocabulary (and covered
  by its distinctness test) but never wired to a live code path until
  now.
- Kept `mask_case`/`export_case` in `controllers/cases.rs` rather than
  extracting a `src/privacy.rs` module — matching how masking was
  already organised in this crate, unlike organization/care-pathway
  which each own a dedicated module. Family capability matrix
  (`agents/share/overview.md`) already reflected this correctly (case's
  "Privacy masking module" cell was `–` before and after; its
  "Record-level ABAC + masking obligations" cell was already `✅`).
- The end-to-end obligation proof (`tests/export_masking.rs`) needed
  its own test binary, separate from the pre-existing `tests/masking.rs`
  (the SEC-G2/G3 concealment proof): both set the process-wide
  `policy()` / `require_auth()` / `compliance::audit_reads()`
  `OnceLock`s, and adding the new test to the existing file let
  whichever test's app-boot ran first silently win the policy for both —
  the second test's env-var changes had no effect, and it failed for a
  reason that looked unrelated to the real cause. Discovered by running
  the DB-gated suite, not by inspection.
- DB-gated: `tests/export_masking.rs` (new) + 2 new tests in
  `tests/requests/cases.rs` (`masked_view_and_export_are_served`,
  `masked_view_and_export_are_404_for_unknown_pid`).
- No SOUP register change (no new dependency).
- Fixed stale spec/AGENTS prose still describing the title search as
  Postgres `ILIKE` in a couple of places missed by S-3.

### Added — Tantivy full-text/fuzzy/phonetic search (2026-08-02)

Repo tasks.md S-3: transfers the care-pathway/organization Tantivy
pattern (S-1/S-2) whole — index module, streaming seam, reindex task
with a boot rebuild, duplicate detection blocked on the index instead
of scanning a capped 1000 rows. What changed is the field set.

- `src/search/` — `CaseIndexSchema`/`CaseIndex` (`pid` STORED;
  `title`/`alternate_titles`/`title_phonetic`/`identifiers`/`keywords`/
  `subjects`/`agency_name` TEXT; `case_number`/`agency_id`/`case_type`/
  `status`/`active` STRING) and `SearchEngine` (`search`/
  `fuzzy_search`/`phonetic_search`/`search_page`/`candidates`). A
  case's defining attribute is who it is about — `subjects` (opaque
  involved-party ids) is now searchable, alongside the agency and every
  identifier scheme.
- `GET /api/cases/search?q=` is now Tantivy-backed with `?fuzzy=true`
  and `?phonetic=true`, and its `X-Total-Count` comes from Tantivy's
  `Count` collector rather than a SQL `COUNT(*)`. Replaces the Postgres
  `ILIKE` title search.
- `POST /api/cases/check-duplicates` now scores a **blocked** candidate
  set (fuzzy title, exact identifier, phonetic title — up to 200) from
  the index instead of an in-memory scan capped at 1000 rows, closing
  the scale cliff where a duplicate past row 1000 was unreachable
  however obvious it was.
- Both endpoints respond `503` (never a silent "no results") when the
  index is unavailable.
- `streaming.rs`'s `*_and_emit` seam indexes/deindexes best-effort after
  every commit, so no write path — native or FHIR — can skip it.
- `tasks/search.rs` — the `search_reindex` CLI task plus a
  rebuild-if-empty on boot, for a fresh deployment or a lost index
  volume.
- `tantivy` added to `compliance/soup.tsv` (IEC 62304 §5.3.3 SOUP
  gate) — indirect relevance: the database stays the source of truth,
  every hit resolves against it through the same record-level ABAC
  concealment as every other read path, so a stale index degrades
  retrieval rather than corrupting a record or bypassing authorization.
- `.gitignore` gains `/data/` (the index's default on-disk path) — a
  derived, rebuildable artifact that must never be committed.
- DB-gated: `search_reaches_secondary_fields_and_tolerates_typos`,
  `check_duplicates_blocks_on_identifier_alone`.

### Changed — loco-rs 1.0.1 (2026-08-02)

- **loco-rs 0.16 → 1.0.1**: sea-orm 1.1 → 2.0, sea-orm-migration → 2.0,
  sea-query → 1.0. Raw `Statement` queries in `models/audit_logs.rs`,
  `src/compliance/erasure.rs`, and `tests/requests/cases.rs` move to
  `execute_raw`; a `useless_conversion` in `models/event_outbox.rs` from
  a now-redundant `.into()`.
- **loco's `ColType::PkAuto` now generates a 64-bit primary key.** The
  `cases`, `audit_logs`, and `merge_records` entities move from `i32` to
  `i64`, along with the audit hash-chain code that carries their row ids
  (`ChainBreak.id`, `Checkpoint.anchor_id`) and the compliance test
  fixtures. `event_outbox` and `entity_links` are unaffected — the
  former's migration writes raw SQL (`id SERIAL PRIMARY KEY`) rather
  than the loco schema DSL, the latter keys on a UUID.
- **sea-orm 2.0 dropped `DatabaseConnection::Disconnected`**, which
  `src/compliance/disclosure.rs`'s test used as a "would fail if
  touched" stand-in to prove the read-audit no-op path never reaches
  the database when auditing is off. Replaced with a `MockDatabase`
  carrying no queued results — added as a `mock`-feature dev-dependency
  so it never reaches a release build.
- No SOUP register change (`compliance/soup.tsv`) — `loco-rs` and
  `sea-orm` were already annotated; this bumps existing dependencies,
  it doesn't add one.
- No behavioural change; verified with the full DB-gated suite (34
  tests, unchanged count) against a freshly migrated Postgres 18.

### Added — pagination on list and search (2026-08-01)

Follows the family convention fixed in `agents/share/restful.md` and
first implemented in organization.

- **`GET /api/cases` and `GET /api/cases/search` take `?limit=` and `?offset=`**
  and report `X-Total-Count` / `X-Limit` / `X-Offset`. The body stays a
  bare array, so no existing caller changes.
- Defaults reproduce the old hard caps (100 / 50), `limit`
  clamps to 500 rather than erroring, and an `offset` past 10 000 is a
  `400` (an unbounded offset makes the database materialise and discard
  arbitrarily many rows — SEC-G7).
- The search total is a `COUNT(*)` over the same predicate rather than
  the page length: a page cannot tell a caller how much there is, which
  is the point of the header.
- **The total is the collection's, not the caller's.** This service
  conceals individual records from callers the record-level policy
  denies (§10); deriving the total *after* concealment would leak
  exactly what concealment hides — how many records a caller is not
  allowed to see. `X-Total-Count` therefore describes the query, and a
  caller may legitimately receive fewer rows than it suggests.
- Pinned by a DB-gated request test walking a window, checking the total
  exceeds the page, the clamp, and the `400`.


### Fixed

- 2026-07-18 — **Two order/design test bugs in the DB-gated suites**
  (QA-CASE-MASK): the SEC-G3 masking test was born failing — its
  subject-only deny tripped the coarse blanket guard before the
  record-level concealment it pins could run; now a resource-scoped
  deny (`resource.case_type=investigation`) exercises the real
  contract (guard admits, each read path conceals). And the
  blanket-enforcement pin duplicated inside the shared requests
  binary was order-dependent (`OnceLock`-cached flag) — removed;
  `tests/enforcement.rs` owns it. Full suite green vs Postgres 18.


### Fixed

- 2026-07-18 — **Unknown-pid reads returned 500, not 404.** loco 0.16's
  `IntoResponse` catch-all maps an unmapped `ModelError::EntityNotFound`
  to a 500, so `GET /…/{pid}` with an unknown pid crashed instead of
  404ing (the organization service was immune — its `http_err` helper
  already mapped it; the copy-adaptors dropped it). Controller lookups
  now route through a `model_not_found` mapping. Family-wide fix with
  per-crate request-test pins.


### Fixed

- 2026-07-18 — **Fresh-database `db migrate` failure.** The
  `…_000004_event_outbox` migration used the loco `create_table`
  helper, which pluralizes table names (`event_outbox` →
  `event_outboxes`); its own index DDL then failed and rolled back
  the entire fresh migrate (zero tables). Rewritten as explicit SQL
  creating exactly `event_outbox`; verified against a fresh
  Postgres 18 (all migrations apply, correct table names). Family-wide
  fix (case, care-pathway, organization, portfolio; patient-flow
  shipped with the explicit-SQL form).


### Security

- **SEC-G8: default-off exposure pin.** A new unit test
  (`default_off_exposes_sensitive_reads_activation_is_a_release_gate`)
  documents explicitly that with `CASE_REQUIRE_AUTH` off (the shipped
  default) the most sensitive reads — a case's PII, the audit trail, and
  the governed `subject_of` cross-service links (§10) — are **open without a
  token**. This exposure is by design (`agents/share/security.md` §4), but
  the test pins it so activation is understood as a **tracked release gate**
  and the default cannot be flipped to "secure" silently by assumption.

- **SEC-G6: trailing slash can no longer downgrade a destructive POST.**
  `derive_action` classified `POST …/merge` etc. via `path.ends_with`,
  so `POST /api/cases/merge/` (trailing slash) fell through to `Write` —
  a non-admin `access=write` caller could reach a destructive op. The
  path is now `trim_end_matches('/')`-normalised before the suffix check.
  Test extends `derive_action_matrix` with the trailing-slash cases.

- **SEC-G2/G3: record-level authorization + masking on every read path.**
  Record-level ABAC + the `mask` obligation were enforced only on the native
  `GET /api/cases/{pid}`; `list`, `search`, `check-duplicates`, and the FHIR
  `read` / `search` took no caller and surfaced cases (pid + title, or the
  full `Task` incl. the sensitive `Task.for` subject) to anyone behind the
  blanket guard. Now `list` / `search` / `check-duplicates` **omit** cases
  the caller may not read (a denied record is indistinguishable from
  no-such-record, §10/§12), FHIR `read` returns `403` on deny and honours the
  `mask` obligation like the native GET, and FHIR `search` filters + masks
  per record. New shared `auth::read_visibility` helper; `mask_case` is now
  `pub(crate)`. DB-gated `tests/masking.rs` proves a `dept=blocked`
  (deny-read) caller cannot discover a case via list / native GET / FHIR
  read, while an ordinary caller sees it on every path.

- **SEC-B6: relay claims outbox rows with `FOR UPDATE SKIP LOCKED`.** The
  Phase-3 relay drained via a plain unlocked `SELECT … WHERE published_at IS
  NULL`, so with more than one instance (stateless horizontal scaling) every
  relay would select and **double-ship** the same rows. `drain_once` now runs
  in a transaction and `Model::unpublished` claims rows with `FOR UPDATE SKIP
  LOCKED`, so a second relay skips the locked rows; the lock is held across
  the send window and released on commit (unpublished rows retry next tick).
  Delivery stays at-least-once (consumers dedupe on `event_id`).
- **SEC-M1: input-size caps close the O(n·m) matcher DoS.** The matcher
  runs O(n·m) character-level string similarity (Jaro-Winkler /
  Levenshtein) and O(n·m) Jaccard over a payload's text fields and arrays,
  so an unbounded single string or array was a CPU/memory DoS — amplified
  across the `check-duplicates` scan. `validation::problems` now rejects
  oversized input with a `422` *before* the record is stored or matched:
  each scalar text field (`title`, `case_number`, `agency_id`,
  `agency_name`) is capped at `MAX_TEXT_LEN` = 1024 chars; each array
  (`alternate_titles`, `subjects`, `keywords`, `identifiers`, `same_as`,
  `in_language`) at `MAX_ARRAY_LEN` = 256 entries; and each string entry
  within an array at `MAX_ITEM_LEN` = 512 chars. Violations are collected
  (report-everything), not short-circuited.
- **SEC-B5: lock merge participants against a concurrent-merge race
  (TOCTOU).** The merge handler already rejects `main == duplicate`
  (`422`), but `main`/`duplicate` were read (unlocked) before the write
  transaction, so two concurrent merges of the same duplicate could both
  see it active and fan its data into different survivors. The `outbox`
  merge path now locks both participant rows `FOR UPDATE` (in pid order, so
  opposing merges can't deadlock) and re-checks the duplicate is still
  active before writing, failing the loser closed (`streaming::merge_and_emit`).
- **SEC-G1: authorise + audit the governed bulk-links read.**
  `GET /api/cases/links` returned **every** `subject_of` (case → person)
  edge across all cases with only the coarse blanket-read gate and no audit
  — so a default read-only caller (or, with enforcement off, anyone) could
  enumerate which persons are subjects of which government cases, exactly
  the §10 governance the aggregator conceals. The handler now authorises
  the cross-case dump as a privileged governed read
  (`authorize_record(Action::Destructive, …)` — the default policy admits
  only `svc=true` machine peers or `admin`; a deployment can grant a
  dedicated reconcile identity) and writes a `links_bulk_read` audit row on
  every surfacing. DB-gated `bulk_links_requires_elevated_authority`
  (401 no-token / 403 default caller / 200 `svc`) in `tests/enforcement.rs`.

### Added — cross-service entity links: bulk-read for reconciliation (2026-07-10)

- `GET /api/cases/links[?since=<rfc3339>]` — every active outbound edge
  across all cases, in the **canonical §4.2 shape** (`edge_id` /
  `edge_kind` field names, `from_ref` = `case:<pid>`; distinct from the
  operator-facing `LinkView`), so the link-graph aggregator deserializes
  it straight into its `LinkedEvent` for reconciliation (design §8). Read
  gated by the blanket guard; `since` bounds an incremental pull.
  `EntityLink::list_all_active`. DB-gated test pins the shape. (A bulk
  read of high-sensitivity `subject_of` edges — finer per-caller
  authorisation is a §10 follow-up.)

### Added — cross-service entity links: write side (`subject_of` case → person) (2026-07-10)

- Landed the **write side** of cross-service entity linking
  (`agents/share/cross-service-linking.md` §4.1, §4.2). Case is the
  **reference** originator (rollout step 2, with a documented deviation:
  the design nominally names person + worker for `same_identity`, but
  those are older axum services with no event bus — case is the first
  loco service that both originates a v1 edge AND has the durable-bus
  outbox to emit `linked`/`unlinked`).
  - New `entity_links` table (`migration/…_000005_entity_links`: `id`
    UUID pk, `from_pid`, `kind`, `to_ref`, `role`, `confidence`,
    `provenance`, `valid_from`, `valid_to`, `deleted_at`) with the
    `UNIQUE (from_pid, kind, to_ref, valid_from)` upsert key declared
    `NULLS NOT DISTINCT` (idempotent even for a null `valid_from`).
  - New endpoints under the case prefix (`controllers/links.rs`):
    `POST` / `GET` / `DELETE /api/cases/{pid}/links`. The write is
    **optimistic** — it stores the assertion and emits an event, never
    calling the target service. Validation admits **exactly**
    `subject_of` (case → person); every other kind or endpoint pair is
    `422`.
  - Depends on the shared `entity-ref` crate
    (`entity_ref::{EntityRef, EntityType, EdgeKind}`) for the URN format
    + edge-kind registry (its `permits(from, to)` is the validator),
    rather than copying it per project.
  - Emits `linked` / `unlinked` on the existing event envelope via a new
    transactional `link_and_emit` / `unlink_and_emit` seam (same
    memory/outbox switch as the CRUD `*_and_emit`). The `Envelope` gained
    an **additive** `data: Option<Value>` field
    (`skip_serializing_if = "none"`) carrying the edge detail
    `{ edge_id, from_ref, to_ref, edge_kind, role, confidence,
    provenance, valid_from, valid_to }`; CRUD events omit it, so their
    wire shape and the frozen `EventView` projection are unchanged, and
    `SCHEMA_VERSION` does not bump.
  - Governance (§10): create AND read authorise at the "read the case"
    level (`auth::authorize_record` on the loaded case) and every
    create/withdraw writes a `linked` / `unlinked` audit row. Per-record
    masking + "denied read indistinguishable from no-such-edge" remain
    follow-ups (spec §13).
  - Tests: DB-free unit (validation accept/reject matrix; `data`-carrying
    envelope with the frozen projection) + DB-gated
    (`tests/requests/entity_links.rs`, `#[ignore]`) create → list →
    delete round-trip asserting `linked` then `unlinked`, idempotent
    re-assert, and the `same_identity` → `422` reject.

### Changed — event bus: audit now joins the outbox transaction (2026-07-09)

- Under the `outbox` transport, the `audit_logs` write now rides the
  **same transaction** as the entity mutation and its `event_outbox` row
  (`agents/share/event-bus.md` §3 — the three "can never disagree"). It
  was previously a best-effort side channel written *after* the
  transaction committed, so a crash or audit failure could leave a
  committed change + event with no audit row. `AuditModel::record` is now
  generic over `ConnectionTrait`; the `create/update/delete/merge_and_emit`
  functions own the audit write (strict/in-txn under `outbox`, best-effort
  logged under `memory`), and the native + FHIR controllers no longer audit
  separately. New DB-gated `tests/outbox_audit.rs` drives `create_and_emit`
  under `outbox` and asserts entity + event + audit all commit together.
  (The `merge_records` history row stays a best-effort side channel — it
  is merge metadata, not the §3 audit trail.)

### Added — authz: ABAC policy authorization inside the blanket guard (2026-07-05)

- ABAC authorization landed (supersedes the earlier per-crate
  roles/RBAC sketch; family contract:
  `agents/share/authorization-attributes.md`). When
  `CASE_REQUIRE_AUTH` is on, a verified PASETO token is further
  checked by the shared policy engine in `authentication-verifier`
  0.3: the request's action is derived from the HTTP method plus the
  crate's destructive named POSTs (`auth::DESTRUCTIVE_POST_SUFFIXES`
  — `/merge`, `/deduplicate`, `/import`), and the policy is evaluated
  over the token's new `attrs` claim, first-match-wins, defaulting to
  allow-read / deny-mutation.
- New env vars `CASE_ABAC_POLICY` (inline JSON) and
  `CASE_ABAC_POLICY_FILE` (path); unset or unparsable ⇒
  `tracing::warn!` + the built-in default policy (`svc=true` ⇒
  everything; `access=admin` ⇒ destructive+write; `access=write` ⇒
  write) — the service always boots. Because case data is personal
  data, deployments can express department / purpose-of-use scoping
  as configured policy rules over the same `attrs` claim —
  configuration, not code.
- `auth::enforce` now takes the HTTP method and the policy and returns
  `403` (deciding-rule reason) for a valid token the policy denies;
  `401` remains missing/bad credential. DB-free unit tests pin the
  family §7 matrix. Flag off ⇒ behaviour-neutral.

### Added — test/ci: DB-backed enforcement "activation proof" (2026-07-06)

- New `tests/enforcement.rs` (its own binary, so the enforcement-on
  `OnceLock`s are isolated from the enforcement-off request suite) boots
  the real router with `CASE_REQUIRE_AUTH=1` and mints in-process
  PASETO v4.public tokens (throwaway Ed25519 key) to pin the full matrix
  over the HTTP stack against Postgres: public path open, protected path
  `401` without a token, `403` for a write without `access=write`
  (default deny-mutation), `200` for a read (default allow-read) and for
  a write with `access=write`. `#[ignore]`d (needs a database).
- CI now runs the DB-gated suites: the test step uses
  `cargo test --all-features --all -- --include-ignored` (previously
  `cargo test` silently skipped every `#[ignore]`d request/enforcement
  test, so they never actually ran). The case service is the family
  reference for this pattern; the activation playbook is in
  `agents/share/jwt-enforcement.md`.

### Added — auth: key-rotation refresh loop (2026-07-05)

- The PASETO key set is now **re-fetched periodically** (verifier 0.8
  `ReloadableVerifier`), so a key rotation at the auth-service is picked
  up **without restarting** this service. `auth::verifier()` is now a
  reloadable holder (the guard and extractors read `current()` per
  request); `auth::spawn_key_refresh` (spawned in
  `app.rs::after_routes`) polls `CASE_PASETO_KEYS_URL` every
  `CASE_PASETO_KEYS_REFRESH_SECS` (default 3600; `0` disables) and swaps
  in the new key set. A failed fetch keeps the current keys (a transient
  auth-service outage never locks callers out). A no-op when
  `CASE_PASETO_KEYS_URL` is unset. Family reference for the pattern.

### Added — authz: hot-reloadable ABAC policy (2026-07-05)

- The ABAC policy is now **hot-reloadable** (verifier 0.7
  `ReloadablePolicy`). `auth::policy()` returns the reloadable holder;
  the guard and `authorize_record` read `policy().current()` per
  request. `auth::reload_policy()` re-reads `CASE_ABAC_POLICY` /
  `CASE_ABAC_POLICY_FILE` and swaps the live policy (malformed ⇒ the
  built-in default, never unprotected). `auth::spawn_policy_watcher`
  (spawned in `app.rs::after_routes`) polls `CASE_ABAC_POLICY_FILE`'s
  mtime every 15 s and reloads on change — operators can edit the
  policy file with **no restart**. A no-op when the file var is unset.
  The case service is the family reference for this pattern.

### Added — authz: record-level resource attributes (2026-07-05)

- Record-level ABAC (this crate is the family reference for
  `authorization-attributes.md` §9). The single-case handlers
  `GET`/`PUT`/`DELETE /api/cases/{pid}` run a second, finer decision
  after loading the record: `auth::case_resource_attrs` derives the
  case's classification into `resource.case_type` / `resource.status` /
  `resource.priority` tokens, and `auth::authorize_record` calls the
  new `authentication-verifier` 0.4
  `Policy::evaluate_with_resource` (path dep bumped 0.3 → 0.4). Gated
  on `CASE_REQUIRE_AUTH`, so a no-op when enforcement is off.
- Deployments can now express, as policy, e.g. "deny write when
  `resource.status=closed` unless `access=admin`" or "deny read on
  `resource.case_type=investigation` unless `dept=investigations`".
  `PUT`/`DELETE` evaluate the **stored** case's attributes (the record
  being modified). No schema change — these are existing fields; a
  per-case sensitivity column stays an optional roadmap add.
- `MaybeAuthUser` gains `claims()`. `GET /api/cases/{pid}` now takes
  `MaybeAuthUser` so a read can be record-gated. DB-free unit tests:
  the resource-attribute mapping (incl. `Custom` lowercasing and absent
  fields) and an end-to-end policy decision (writer denied on a closed
  case, allowed on an open one, admin overrides).
- **Environment attributes** (verifier 0.4 → 0.5). The record-level
  pass now also supplies request context via
  `Policy::evaluate_with_context`: `auth::request_env_attrs` derives
  `env.hour` / `env.after_hours` (UTC) at the service edge (the engine
  stays deterministic), so a deployment can add e.g. "deny write when
  `env.after_hours=true` unless `access=admin`". Verifier 0.5 also adds
  `$sub`/`$email` value templates for ownership rules
  (`resource.owner: ["$sub"]`). DB-free test for the working-hours
  derivation.
- **Mask-on-allow obligation** (verifier 0.5 → 0.6). `authorize_record`
  now returns the decision's **obligations**, and `GET /api/cases/{pid}`
  honours a `mask` obligation by returning a **redacted** case
  (`mask_case` drops `subjects` / `identifiers` / `same_as` / case
  number, keeping the descriptive shell). A policy can thus attach
  `"obligations": ["mask"]` to a conditional read (e.g. cross-department
  access), turning ABAC into the driver for the case service's masking.
  DB-free test for the redaction.

### Added

- **Boot-time paseto-keys-over-HTTP fetch** (the spec §13 follow-up, done
  2026-07-04). New optional env var `CASE_PASETO_KEYS_URL`: when set
  (non-blank), `auth::init` — called from `App::after_routes`, before the
  app serves traffic — fetches the auth-service's published Ed25519 key
  set once over HTTP via `Verifier::from_paseto_keys_url` (the
  `authentication-verifier` crate's `fetch` feature, now enabled). On
  success the fetched key set **wins** over the `CASE_PASETO_KEYS` env
  key set (`tracing::info!`); on failure the service logs a
  `tracing::warn!` and falls back to the env path, so it **always
  boots**. Unset/blank ⇒ prior behaviour unchanged (env key set, else
  empty reject-all). Fetch is once-at-boot only — no refresh loop
  (rotation-triggered refetch is tracked in spec §16). The seeding is
  idempotent (`OnceLock`), and the fetch-or-fallback helper
  (`auth::fetch_or`) is dependency-injected (URL / issuer / audience /
  fallback passed in) so tests cover it without the process global: a
  `#[tokio::test]` local ephemeral-port HTTP listener proves a token
  signed by the served key verifies via the fetch-built verifier, and a
  fast-failing URL (`http://127.0.0.1:1/`) proves fallback without
  panic. Existing env-key auth tests unchanged and green.

### Fixed

- `src/auth.rs` test-module imports had rustfmt drift (an over-long
  `rusty_paseto` `use` line) that broke the crate's `cargo fmt --check`
  gate. Reformatted with `cargo fmt`; no behavioural change, tests
  unchanged and green.

### Changed

- **Auth pivot.** The family
  authentication model moved from **RS256 JWT + JWKS** to **server-side
  cookie sessions + offline PASETO v4.public verification** (published
  Ed25519 key replacing the JWKS) — see
  [`agents/share/authentication-sessions.md`](../../agents/share/authentication-sessions.md)
  as the source of truth; RS256/JWKS are decommissioned. Human-facing
  docs (README / AGENTS / index) now describe PASETO v4.public offline
  verification and "blanket auth enforcement"; the `CASE_REQUIRE_AUTH`
  flag and enforcement semantics are unchanged — only the credential
  checked changes. The runtime `src/auth.rs` verifies PASETO v4.public
  via `authentication-verifier` (env-configured `CASE_PASETO_KEYS` /
  `CASE_TOKEN_ISSUER` / `CASE_TOKEN_AUDIENCE`); the
  paseto-keys-over-HTTP fetch follow-up is tracked in
  [spec §13](./spec/index.md).
- **Documentation harmonization pass.** Expanded `index.md`'s "Worked
  flow" to the full v0.1 surface (list / search / update / delete /
  merge / merges-recent / whoami / audit / events / OpenAPI+Swagger /
  metrics — previously only create / read / dedupe / match), and added a
  worked **merge** request/response example (`{main_pid, duplicate_pid,
  reason?}` → `{main_pid, duplicate_pid, main}`) with its `422` / `404`
  cases and the two-audit-row note (`merged` on the survivor,
  `merged_into` on the duplicate). Removed a duplicate `- main` entry in
  the CI workflow's `push.branches` list. No behavioural change.

### Added

- **Prometheus metrics** at `GET /metrics.prom` (parity with the older
  Axum services). New `src/metrics.rs` owns a process-wide
  `OnceLock<Metrics>` (`Metrics::global()`) holding a `prometheus::Registry`
  with four CRUD counters — `case_created_total`, `case_updated_total`,
  `case_deleted_total`, `case_merged_total` — plus an `http_requests_total`
  `IntCounterVec` labeled by `method`/`path`/`status`. `Metrics::render()`
  encodes the registry to Prometheus text-exposition format
  (`text/plain; version=0.0.4`). A new root-mounted loco route
  (`controllers/metrics.rs`, registered in `app.rs` alongside the docs
  routes — **not** under `/api`) serves it with that content type. The path
  is added to `auth::is_public_path`, so it stays public even under blanket
  JWT enforcement. The cases controller increments the matching counter on
  each create / update / delete / merge success path. The OpenAPI document
  (`src/openapi.rs`) gains a `/metrics.prom` entry under an `observability`
  tag. Un-gated unit tests pin: `render()` yields valid Prometheus text
  (HELP/TYPE lines + a non-zero sample + the label vec), the content-type
  constant, the new `enforce` public-path case, and the OpenAPI entry.
- **Durable event bus — Phase 1** (canonical envelope + publisher seam,
  per [`agents/share/event-bus.md`](../../agents/share/event-bus.md)
  §4–§5). `src/streaming.rs` now models a versioned `Envelope`
  (`event_id: Uuid` dedup key, `schema_version` const `1`, `entity`
  `"case"`, `kind`, `pid`, `seq`, `actor: Option<String>`, `name`) and a
  flat `EventView { kind, pid, name, seq }` projection, with
  `From<&Envelope>`. The free functions are now a thin
  `EventPublisher` trait (`publish` / `recent`) with an
  `InMemoryPublisher` ring buffer as the process-wide global. A new
  `publish_with_actor(kind, pid, name, actor)` records the verified
  caller `sub`; the CRUD/merge handlers pass the `actor` they already
  extract from `MaybeAuthUser`. `occurred_at` and the full-record `data`
  snapshot are deferred to the Phase 2 outbox (no new dependency added).
  Pure refactor: behaviour identical and the `GET /api/cases/events/recent`
  wire shape (`{kind, pid, name, seq}`) is unchanged. Un-gated unit tests
  cover envelope serde round-trip + `schema_version == 1`, the projection's
  exact keys, `InMemoryPublisher` publish→recent, actor populated/None,
  and seq monotonicity. Phases 2–3 (transactional outbox → Fluvio) remain
  infra-gated roadmap.
- **Blanket JWT enforcement** (family contract
  [`agents/share/jwt-enforcement.md`](../../agents/share/jwt-enforcement.md)),
  **off by default**. A new env flag `CASE_REQUIRE_AUTH`
  (`1`/`true`/`yes`/`on` ⇒ on; unset/blank/other ⇒ off) gates an Axum
  `from_fn` middleware wired in `App::after_routes`: when on, every
  non-public request without a valid bearer token is rejected with `401`;
  `/_health`, `/_ping`, `/api-docs/openapi.json` and `/swagger-ui*` stay
  public. The flag is read once per process. Case data is personal data,
  so this gate is the access-control boundary in front of the case API.
  New `src/auth.rs` surface: pure `parse_bool`, `require_auth`,
  `is_public_path`, and a unit-testable `enforce(require_auth, path,
  headers, verifier)`. Un-gated unit tests pin the decision (off/no-token,
  on/public, on/protected/no-token, on/valid, on/expired, on/tampered,
  plus `parse_bool`); a DB-gated `#[serial]` request test asserts un-authed
  `GET /api/cases` ⇒ `401` while `GET /api-docs/openapi.json` ⇒ `200`.
  Activation (setting the flag) and paseto-keys-over-HTTP fetch remain
  operational follow-ups.

## [0.1.0] - 2026-06-13

Inaugural release. A loco.rs governmental **case** registry, copy-adapted
from the proven `care-pathway-service` with the domain swapped from care
pathway to case.

### Added

- **`cases` table** (`pid`, denormalised `title`, full `Case` payload as
  JSONB `data`, `active`, soft-delete) + `audit_logs` + `merge_records`,
  via `sea-orm-migration`.
- **Embeds `case-matcher` directly**: the API DTO *is*
  `case_matcher::Case`, stored verbatim and matched with the canonical
  engine — no separate model or adapter.
- **CRUD controller** (`/api/cases`): create / list / get / update /
  soft-delete, plus `GET /search?q=` (Postgres `ILIKE` on `title`),
  `POST /match`, `POST /check-duplicates`, `POST /merge`,
  `GET /merges/recent`.
- **Validation → `422`** (family convention): blank `title`, malformed
  `opened_date` (ISO-8601 `YYYY` / `YYYY-MM-DD`), blank identifier value,
  blank `subjects` / `keywords` entries; one response lists every
  problem (`src/validation.rs`).
- **Record merge** (`src/merge.rs` + `models/merge_records.rs`): union
  list fields, keep main's scalars (fall back to the duplicate's), add
  the duplicate's title as a former `alternate_titles` entry; `422` on
  self-merge, `404` on unknown pid.
- **Audit log + in-memory event stream** on every CRUD/merge
  (`models/audit_logs.rs`, `src/streaming.rs`; `created` / `updated` /
  `deleted` / `merged`), with audit / event query endpoints.
- **Offline RS256 JWT verification** (`src/auth.rs`, embeds
  `authentication-verifier`): `GET /whoami` proves end-to-end JWKS
  verification; CRUD/merge stamp the audit + merge `actor` from the
  verified caller. Env: `CASE_JWKS`, `CASE_JWT_ISSUER`,
  `CASE_JWT_AUDIENCE`.
- **OpenAPI 3 + Swagger UI** (`src/openapi.rs`, `controllers/docs.rs`):
  `/api-docs/openapi.json` + `/swagger-ui`.
- **Tests.** DB-free unit tests (validation, merge, auth crypto, openapi,
  streaming, `escape_like`) + `tests/matching.rs` (matcher embedding +
  JSON round-trip) run on `cargo test`. Request-level integration tests
  (`tests/requests/cases.rs`, loco testing harness) cover every endpoint;
  `#[ignore]`-gated on a PostgreSQL `DATABASE_URL` (`cargo test -- --ignored`).

### Notes

- MVP scope is CRUD + `ILIKE` title search + matching. Tantivy full-text
  search, search-blocked dedup candidates, durable event bus, privacy,
  and blanket `/api/*` JWT enforcement are tracked in spec §13.
