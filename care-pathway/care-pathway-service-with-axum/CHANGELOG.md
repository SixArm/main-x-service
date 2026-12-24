# Changelog

All notable changes to this crate are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec/index.md](./spec/index.md), [README.md](./README.md), [AGENTS.md](./AGENTS.md).

## [Unreleased]

### Fixed — bulk jobs belong to their submitter

- With enforcement on, a bulk job's status, its place in `GET /bulk-jobs`, and
  the FHIR `$export` status, file and cancel routes are for its submitter, or a
  caller the policy allows destructive actions (`access=admin` and `svc=true`
  under the built-in one). Anyone else gets the `404` an unknown job gets. Any
  reader used to see every job and its download link.
- An `Idempotency-Key` finds only the sender's own job. The same key from another
  caller used to return the first caller's job. Migration
  `2026122400000001_bulk_jobs_key_per_actor`.

### Fixed — the insight views follow the read

- `GET /insights/*` leave out pathways the caller may not read and mask what is
  masked for them. Their totals, counts and gap findings therefore cover the
  caller's own view, not the whole registry.

### Fixed — record-level decisions on writes (UPD-2)

- Update, delete, merge, erase and a review decision, and FHIR update and
  delete, now take the record-level policy decision on the stored pathway. A
  denial is `403`, and so is a write by a caller for whom the record is masked.
  A policy on `resource.*` used to govern reads only.
- `GET /{pid}/masked`, `/{pid}/audit` and `/{pid}/audit/disclosures` answer
  `403` to a caller who may not read the pathway. The two trails used to list
  its rows.
- `GET /events/recent` leaves out pathways and enrolments the caller may not
  read and blanks the name of a masked one. `GET /review-queue` and
  `deduplicate` leave out an item naming a pathway the caller may not read.
- Bulk import refuses a row that would replace a pathway the submitter may not
  write (`forbidden` in the error report). Bulk export, and the FHIR `$export`,
  leave out what the submitter may not read and mask what is masked for it,
  `full` profile included.

### Fixed — a FHIR read during a database outage

- `GET /fhir/PlanDefinition/{id}` answers `500` when the database fails. It
  answered `404`, which tells a client the record does not exist.

### Fixed — merge and delete races (UPD-3)

- A merge reads both pathways after locking them, so it no longer undoes an edit
  that committed while it waited.
- The merge-history row commits with the merge. It used to be written afterwards
  and its failure only logged.
- A delete that waited for another delete is `404` and publishes no second
  `deleted` event.

### Fixed — what an erasure left behind (UPD-4)

- An erasure takes the pathway's name out of the event outbox and the in-memory
  event stream, journey-link events included. Published outbox rows are deleted;
  one still to be sent ships with the name `(erased)`.
- The answer has a new field, `also_held_by`: the records this one was merged
  with that are not erased and may still hold its content. **The erasure is
  complete only once each of those has been erased too**; it does not cascade.
- The `erased` audit row records `outbox_rows_cleared` and the `also_held_by`
  count.

### Fixed — erasure, merge, update and masking

- Erasing a pathway that is already deleted or merged away now destroys its stored
  payload. Before, the payload stayed and `payload_erased` was `false`.
- Erasure also clears the payload copies in the merge history, and a database
  error during the lookup is now an error, not a successful empty erasure.
- Merging a pathway into itself is refused (`422`) however its id is spelled. An
  upper-case copy of the same id used to retire the record.
- An update that races a delete or an erasure no longer writes onto the deleted record.
  It answers `404`, over REST and FHIR.
- Any `mask` obligation now masks. `mask:<group>` and a malformed `mask:`
  used to return the unmasked record.
- `GET /audit/recent`, `/{pid}/audit` and `/merges/recent` return `snapshot` and
  `transferred` as `null` where the caller may not read the pathway unmasked,
  journey-link rows included. They used to return the whole payload.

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

- Fluvio connections can now use mutual TLS: `CARE_PATHWAY_FLUVIO_TLS_DOMAIN`,
  `_TLS_CA_FILE`, `_TLS_CERT_FILE` and `_TLS_KEY_FILE`. A broker that is not
  on loopback and has none is refused, and the relay does not start,
  unless `CARE_PATHWAY_FLUVIO_ALLOW_INSECURE=true`. Before this, events always
  crossed the network in clear.

### Added — the S3 store's key exchange is measured (PQC-3)

- `tests/post_quantum_handshake.rs` (feature `s3`) records, at a local TLS
  server, that the artifact store negotiates `X25519MLKEM768`. `rcgen` is a
  new dev-dependency.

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

### Fixed — `merged` events name the retired record (AUD-G11)

- The `merged` event had no `merged_from`. The link-graph aggregator
  refused it as invalid and kept it in `dead_letters`, so it never moved the
  merged record's edges. The field is now set. Events published before this
  change are not repaired.

### Added — `deduplicate` says what it covered (AUD-M19)

- The response has `all_records_scanned` and `all_pairs_compared`. A scan
  reads only part of a large registry, and nothing said so before. The
  coverage itself is unchanged.

### Fixed — search catch-up blocked the async runtime

- Catch-up wrote the index on an async worker thread. A slow write could hold
  up other tasks, the one returning a database connection included, until
  requests timed out waiting for one. The write now runs off the runtime.

### Added — search catch-up (AUD-G9)

- Each replica now catches its search index up with writes made elsewhere or
  missed here, erasures included. New migration, four `care_pathway_search_*`
  metrics, `CARE_PATHWAY_SEARCH_SYNC_INTERVAL_MS` and
  `CARE_PATHWAY_SEARCH_SYNC_BATCH_SIZE`. The first start after upgrading reads
  every care pathway once.

### Fixed — default event topic (AUD-G13)

- The default topic is now `mxi-care-pathway-events`; Fluvio refuses the dots used
  before, so the real-broker relay could not publish with the default.

### Fixed — duplicates missed among namesakes

- With more than 200 search candidates, a care pathway sharing the exact name
  of a new one could be left out and the duplicate not flagged. Every care pathway
  with that name is now compared too, up to 1,000, in
  duplicate check, create and bulk import (AUD-M15). New index migration `2026120500000001`.

### Added — outbox metrics

- `/metrics.prom` now reports the event outbox backlog, the age of the next
  row to send, whether that read worked, and failed sends
  (`care_pathway_outbox_*`, AUD-M6).

### Changed — outbound TLS prefers post-quantum key exchange

- TLS now uses `rustls` on `aws-lc-rs` with `prefer-post-quantum`, so the
  hybrid `X25519MLKEM768` is offered first; a peer without it still gets a
  classical group. So does the S3
  artifact store. PostgreSQL connections are **not** covered:
  `sqlx` still takes `ring`. See
  [post-quantum cryptography](../../spec/post-quantum-cryptography/main-x-service.md). Test: `tests/post_quantum_tls.rs`.

### Added — FHIR PlanDefinition CRUD and relay drain tests

- `tests/requests/fhir.rs` `fhir_plan_definition_crud_and_errors`: create
  → read → update → delete → `404`; a non-JSON body on create and update
  and an untitled PlanDefinition are client-error `OperationOutcome`s; a
  5000-character title is `422` (the native validation applies on FHIR
  writes); an unknown id is `404` on read, update and delete. The FHIR
  controller was 57% covered with the DB suite.
- `tests/relay_drain.rs`: a failing sink publishes nothing, a working one
  stamps `published_at` without resending, and the retention purge removes
  published rows; no broker needed.

### Added — screening reach and timing (entity T-15c)

- `GET /api/care-pathways/{pathway}/screening?instrument=` reports, for
  one catalogued instrument, how many enrolled instances have a first
  screen (unscreened ones stay in the denominator), the median and p90
  days from clock start to it, and the positive share of the screened.
  `within_days` bounds a timely screen. Reach, timing and positive share
  are withheld together when any cell is small, and the attrition record
  is returned. `404` for a caller denied the pathway or under `mask`.

### Changed — record-level decisions on the instance layer (entity T-15h)

- With `CARE_PATHWAY_REQUIRE_AUTH` on, every instance, cohort and
  time-analysis endpoint now takes the record-level decision against the
  enrolment's pathway template. **A denial is `404`**, so an enrolment on a
  pathway the caller may not read is indistinguishable from none. A `mask`
  obligation withholds `subject_ref` and mental-health (or unclassifiable)
  measures, and such a caller may read but not write. `caseload`,
  `overdue-reviews`, `stalled`, `care-team-load` and `flow` leave a denied
  pathway out. With enforcement on, `/metrics.prom` no longer labels a
  pathway whose `sensitive_setting` is true. With enforcement off nothing
  changes. **Behaviour change for deployed policies:** a policy that
  denied a pathway's read now also hides its enrolments.

### Added — instrument catalogue for measures (entity T-15b)

- `POST /api/instances/{pid}/measures` accepts an `instrument` id. The
  measure is then that instrument's total score: `value_numeric` is
  required and range-checked, and `name` defaults to the instrument's.
  Responses carry a derived `screen_positive`. New
  `GET /api/instances/instruments` serves the catalogue (IPAT, PCL-5,
  PHQ-9, GAD-7, IES-R, HADS-A/D). Migration `…00000018` adds a nullable
  `instance_measures.instrument`. Free-named measures are unchanged. A
  screen is not a diagnosis, and no licence is marked confirmed: see each
  entry's `licence_note`.

### Changed — sensitivity follows content (entity T-15a)

- `resource.sensitive_setting` is now `true` for a pathway with any
  ICD-10 chapter V (`F…`) or ICD-11 chapter 06 (`6…`) condition code,
  whatever its `care_setting`, as well as for mental-health and
  palliative settings. A policy keyed on it therefore now covers, for
  example, an `Inpatient` critical-care psychology pathway. **Check a
  deployed policy** that grants something only to non-sensitive
  pathways: pathways with those codes now fall on the other side of it.
  SNOMED CT codes are not classed.

### Fixed — record-level reads on FHIR (CP-FH1)

- With `CARE_PATHWAY_REQUIRE_AUTH` on, `GET /fhir/PlanDefinition/{id}`
  takes the REST read's record-level decision: a denied pathway is a
  `403` `OperationOutcome`, and a `mask` obligation serves the masked
  pathway. FHIR search leaves a denied pathway out of the Bundle, and
  `total` counts only what is shown. Nothing changes with the flag off.

### Changed — review queue paging (CP-RQ1)

- `GET /api/care-pathways/review-queue` pages by signed cursor:
  `?limit=&cursor=` and `Link: rel="next"` while more follow, like
  `GET /api/care-pathways`. A `limit` above 500 is a `422` where it used
  to be clamped to 500, so a queue longer than 500 can now be read to
  its end. `total` counts the page, as before.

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

### Added — match evidence (spec §6.21, §13 CP-T5)

- Every scored pair carries the matcher's `evidence` (weight in bits,
  fields compared, contradictions, strength, per-term components) per
  `agents/share/match-evidence.md`: `/match` results,
  `check-duplicates` hits, and review-queue items. Evidence names
  components, never field values.
- Migration `2026110900000017_review_queue_evidence`: a nullable
  `review_queue.evidence` JSONB column, written by the batch scan and the
  bulk-import keyless-duplicate path, refreshed on re-scan, and returned
  by `GET /review-queue`. Older rows read `null`.
- `src/frequencies.rs`: pathway-name value frequencies
  (`MIN_FREQUENCY_POPULATION = 1_000`; a per-scan table for
  `/deduplicate`; a 10-minute lazily rebuilt cache, capped at 200,000
  records, for `check-duplicates` and import).
- OpenAPI: `Evidence`, `ReviewQueueItem`, the batch-scan schemas, and the
  `/deduplicate` operation.

### Changed — auto-merge only on `Proven`

- `POST /deduplicate` takes `auto_merge_threshold` (default `0.95`) and
  queues a pair `automerged` only when its score clears it **and** its
  evidence is `proven`. `consistent` and `contradicted` pairs queue
  `pending` at any score; the bulk import still always queues `pending`.
  Previously nothing was ever marked `automerged`. Nothing is merged
  automatically either way.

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

### Changed

- **Persistence is sqlx, not SeaORM** (`spec/tech-stack/index.md` §5;
  spec §13 SQLX-1). Every statement is a `query!` / `query_as!` /
  `query_scalar!` literal in `src/models/`, checked at compile time
  against the committed `.sqlx/` data (`SQLX_OFFLINE=true` builds). The
  instance layer's tables (`pathway_instances` and the five `instance_*`
  tables) have row modules of their own, and the SQL that lived in the
  instance, time-based-analysis, export, data-quality and link
  controllers, the journeys seed task, the relay purge, the bulk
  stable-key lookups, the lost-job reconcile, the MAC re-sign walks and
  `db truncate` moved into `src/models/`. Optional filters are static
  parameters, so there is no `QueryBuilder` and no SQL allowlist entry.
  Hash chain, checkpoints, record digests and MACs, the outbox, soft
  delete, merge, the review queue, bulk import/export, cursor paging,
  `continues_as` links, ABAC and every serialized row behave as before.
- **Migrations are plain SQL** under `migrations/` (16 reversible
  pairs, one per old migration, in the same order), run by
  `sqlx::migrate!`; the `migration/` crate is gone. The schema is
  unchanged (`pg_dump --schema-only` of an old and a new database is
  identical outside the bookkeeping tables), but the bookkeeping table is
  now `_sqlx_migrations`, so a database an old build migrated must be
  recreated. `db migrate | down | reset | status` run through
  `axa::sqlx`.
- The audit chain's advisory lock, head read and insert run on one
  connection. Under a transaction the lock covers both, as before; on
  the pool each is still its own implicit transaction.
- A bulk job's `start` / `complete` / `fail` update writes the columns
  it leaves alone back with their stored values (`COALESCE`), where the
  `SeaORM` update left them out; the stored row is the same.
- The SOUP register lists `sqlx` in place of `sea-orm` and `migration`.

### Fixed

- **GDPR erasure is one transaction** (spec §13 ER-1). The tombstone,
  the audit redaction and the chained `erased` row ran with no
  transaction, so a failure part-way left a record half erased with no
  `erased` row; they now commit or roll back together, with the chain's
  advisory lock (`AuditModel::lock_chain`) held from before the
  redaction sweep.
- **Erasure removes the record from the full-text index.** The erased
  name and payload stayed in the Tantivy index; they are removed after
  the commit, as soft delete does.
- **`db truncate` clears every service table** (spec §13 CP-T1). It
  cleared only `merge_records`, `audit_logs` and `care_pathways`, leaving
  `entity_links`, `event_outbox`, `bulk_jobs`, `review_queue` and the six
  instance tables, so a truncated database still held instances, links,
  unsent events, jobs and review pairs for pathways it no longer had.
  The thirteen tables are cleared children first. DB test
  `truncate_clears_every_service_table` seeds a row in each; it failed
  before, listing the ten tables left.
- **Merge locks both rows** (spec §13 CP-M1, SEC-B5). The handler reads
  the survivor and the duplicate unlocked, and the merge wrote them with
  no lock or re-check, so two concurrent merges could fold one duplicate
  into two survivors, or write into a survivor already merged away.
  `streaming::merge_and_emit` now locks both rows `FOR UPDATE` in pid
  order inside its transaction, under both transports, and re-checks
  that both are still active; a merge that lost the race fails closed
  with `404` and writes nothing. DB tests
  `merge_refuses_a_duplicate_retired_after_it_was_read` and
  `merge_waits_for_a_concurrent_lock_then_fails_closed` (a second
  connection holds the duplicate's lock; the test waits until Postgres
  reports the merge blocked) both failed before, the merge succeeding.
- **Concurrent bulk imports of one stable key make one row** (spec §13
  SEC-B3). The per-row upsert took no lock, so two imports of the same
  key could both miss in the lookup and both insert. It now takes
  `pg_advisory_xact_lock(hashtext('care_pathway' || ':' || key))` on its
  own transaction before the lookup and writes on that transaction
  through the new `streaming::create_on` / `update_on`; under the
  `outbox` transport the outbox and audit rows commit with it, under the
  lock. `create_and_emit` / `update_and_emit` are now those two on a
  transaction of their own; the memory-transport event, best-effort
  audit row and index update follow the commit
  (`streaming::AfterCommit`). DB test
  `two_upserts_of_one_stable_key_give_one_row` holds the first upsert
  open, waits until Postgres shows the second blocked on the lock, then
  checks one row; with the lock removed it fails with two. DB-gated
  suite 100 → 104.

### Added

- DB tests `a_written_record_verifies` (INT-V1 guard; passed on the old
  code too), `erasure_failing_late_leaves_nothing_changed`,
  `erasure_removes_the_pathway_from_the_search_index`, and the relay
  poll's `the_poll_skips_rows_another_relay_holds`, which replaces a
  unit test that read the SQL text `SeaORM` generated.

### Changed

- **`GET /api/care-pathways` and `GET /api/care-pathways/search` page by
  cursor** (`axa::cursor_pagination`, spec §6.2). `?limit=` sizes a page
  (default 100 / 50, at most 500) and a signed `?cursor=` names the next
  one, carried in `Link: <…>; rel="next"` while more rows follow. The
  body is still a bare JSON array. **Breaking:** `?offset=` is gone, and
  so are `X-Total-Count`, `X-Limit` and `X-Offset`; a `limit` above 500,
  zero or unparseable is a `422` rather than clamped or defaulted, and a
  cursor this service did not sign, or one carried to another query, is
  a `422`. The `400 offset_too_large` (SEC-G7) is gone with the offset
  it bounded. The unused `Model::count` and `Model::search_count` count
  queries are removed.

### Added

- `CURSOR_KEY` (at least 32 bytes) signs page cursors. Production
  refuses to start without it, and every replica must share it; elsewhere
  an unset key is random for the process, so cursors stop working when it
  restarts.

### Changed

- Paging comes from `axa::pagination` (`Limits`, `PageParams`,
  `Page::respond`, `escape_like`) in place of this crate's own helpers,
  with the same defaults, maxima, headers and `offset_too_large` code. An
  unparseable `limit` or `offset` now falls back to the default, as
  `spec/restful` §7.1 says, where it was a `400`.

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
  feature). `src/observability.rs`, `tests/otlp_middleware.rs`, and the
  direct `opentelemetry*` and `tracing-opentelemetry` dependencies are gone,
  along with their SOUP-register rows. `App::init_logger` starts export,
  `App::with_telemetry` layers the request metric and `traceparent` header,
  and `App::on_shutdown` sends what is queued.
- **Breaking for deployments:** an unset `OTLP_ENDPOINT` now means export
  is off, where it meant `http://localhost:4317`. Plain `http` to a host
  other than this one stops the service at boot unless
  `OTLP_ALLOW_INSECURE=true`. The exported request span is axa's
  `http-request`, where it was `http.server.request`.
- axa 0.6.1. Every error axa answers is an RFC 9457 problem,
  `application/problem+json`, with `code` in place of `error` and `detail` in
  place of `description`. Axum's own refusals, such as an unknown route's `404`,
  are problems too, and a violated unique or foreign key constraint answers
  `409`, not `500`. Successes, this service's own envelope, and FHIR errors do
  not change.

### Security

- **`/api/compliance/sbom` needs a verified caller,** even with `CARE_PATHWAY_REQUIRE_AUTH` off.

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
`CARE_PATHWAY_KEYCLOAK_URL` / `_REALM` / `_AUDIENCES` / `_ROLE_MAP[_FILE]` /
`_REQUIRE_VERIFIED_EMAIL`; unset URL => off; a malformed configuration logs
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

### Added — CP-T1: batch `/deduplicate` scan (2026-09-13)

`POST /api/care-pathways/deduplicate` — the one piece of the
`review_queue` story T-10 left standing. Pairwise-scores up to
`CHECK_DUPLICATES_SCAN_CAP` (1000) active rows (upper-triangular, no
self-comparison) and persists hits into the *same* stored
`review_queue` T-10's bulk-import pipeline already writes to, via the
identical `review_queue::upsert` primitive — `provenance = "operator"`
for a scan hit vs. `provenance = "import"` for a keyless bulk-import
row. A re-scan upserts the same row (refreshing its score) rather than
duplicating it; a decided pair keeps its decision. Does not merge
anything — confirming a pair is a separate, manual step (decide, then
the pathway's own `POST /merge`), matching organization's/case's own
`/deduplicate` scope.

- `src/controllers/review_queue.rs` (extended): `deduplicate` handler +
  `BatchDeduplicationRequest`/`BatchDeduplicationResponse`, mounted at
  `POST /api/care-pathways/deduplicate` (already classified
  `Destructive` under ABAC — `auth::DESTRUCTIVE_POST_SUFFIXES` already
  named it, confirming this was planned but never built until now).
- `src/controllers/care_pathways.rs`: `CHECK_DUPLICATES_SCAN_CAP`'s doc
  comment corrected — it had been dead since `check-duplicates` moved
  onto search-blocking (spec §13 T-6), and is now genuinely read by the
  batch scan it was originally sized for.
- Tests: `tests/requests/review_queue.rs` (new, 2, DB-gated) — the full
  scan → list → decide → `422` (already-decided) → `404` (unknown)
  round trip, plus a pin that an unrelated pair below the matcher's
  threshold is never queued. `cargo test --lib` (484), `cargo test --
  --ignored` against a real Postgres (81, including the 2 new), `cargo
  fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo deny
  check`, `cargo bench --no-run`, and the MSRV check
  (`cargo +1.96 check --all-targets`) all clean.

### Added — T-10: native (non-FHIR) bulk import/export API (2026-09-12)

`src/bulk/` — async, job-based bulk import + export over the
`bulk_jobs` table this crate already carried for FHIR Bulk Data
`$export` (no second migration): `POST`/`GET /api/care-pathways/import`,
`POST`/`GET /api/care-pathways/export`, `GET
/api/care-pathways/bulk-jobs` (filterable by `kind`/`status`), drained
by a loco `worker`-queue `BackgroundWorker`. JSONL (lossless reference)
+ CSV/TSV codecs (no Parquet — a deliberate narrowing matching
organization's/case's own BLK-5 rollout). Stable-key upsert
(`src/bulk/stable_key.rs`): a deterministic identifier
(DOI/Wikidata/`GuidelineId`/URI/UUID, tried in that order) → the
provider-scoped `(provider_id, pathway_code)` pair → `pid`. A keyless
row runs the same search-blocked matcher duplicate detection
`check-duplicates` uses and — above `Confidence::Medium`'s 0.7 bound —
is still created (never silently dropped) and queued in a **newly
added** `review_queue` table (this crate had none; `provenance =
"import"`, case's own BLK-5 precedent). Every written row goes through
`streaming::create_and_emit`/`update_and_emit`, so it gets the same
event/audit/search-index side effects as one created interactively.
Export defaults to `crate::privacy::mask_pathway` (masked); the
unmasked `full` profile is `Destructive` under ABAC. Every export is
audited, gating delivery even for a zero-row export (SEC-B8).

- `src/bulk/{mod,columns,csv,jsonl,stable_key,error_report,pipeline,worker,handlers}.rs`
  (new) — the codecs, the pipeline, the worker, and the REST handlers.
  `src/bulk/store.rs` (existing, unchanged) already supported local
  filesystem + S3, so native bulk inherits both for free — unlike
  organization's/case's own local-only BLK-5 rollouts.
- `src/models/bulk_jobs.rs` (extended): `status::COMPLETED_WITH_ERRORS`;
  `submit` now delegates to a new `submit_with_ttl` (adds a caller-chosen
  retention window and reports whether an idempotency-key lookup reused
  an existing job — FHIR's own 15-minute `JOB_TTL_SECS` submit path is
  unchanged); `set_input_url`, `finish_import`; `recent` gained
  `kind`/`status` filters.
- `src/models/review_queue.rs` (new) + `migration/…_review_queue.rs`
  (new) — the stored duplicate-review queue, `provenance` from day one
  (mirrors case's own BLK-5, not organization's, since case also had no
  pre-existing table to migrate around).
- `src/controllers/review_queue.rs` (new) — `GET
  /api/care-pathways/review-queue` + `POST
  /api/care-pathways/review-queue/{id}/decision`.
- `Cargo.toml`: added the `csv` dependency; corrected the `axum-test`
  dev-dependency pin from a stale, unused `"21.1"` to `"17.3"` (the
  exact version loco-rs 1.1.0 depends on internally,
  `loco_rs::TestServer`) — the two had silently diverged into duplicate
  copies of the same crate, found while wiring this task's own
  multipart-upload request tests.
- Three disclosed scope decisions (full rationale in `src/bulk/`'s own
  module docs, `spec/13-tasks.md` T-10, and this crate's `spec/index.md`):
  the `active` (soft-delete) column round-trips on export but is never
  applied on import; `in_language` is JSON-encoded like every other
  array column (entity spec §9.4 groups it with the "one column each"
  scalars in prose, but a list value still needs JSON-in-cell to
  round-trip — read as "still one column" rather than a contradiction);
  the per-row upsert is not SEC-B3 advisory-lock-protected, the
  identical structural gap organization's and case's own BLK-5 rollouts
  documented.
- Tests: `tests/requests/bulk.rs` (new, 9, DB-gated) — idempotent
  re-import at both stable-key tiers, CSV/JSONL round-trip, keyless
  dedupe-to-review, masked vs full export, zero-row export still
  audited, `include_soft_deleted` rejection, unsupported-format `400`,
  `bulk-jobs` listing. `src/openapi.rs` gained the seven new paths +
  a pinning test. `cargo test --lib` (483), `cargo test -- --ignored`
  against a real Postgres (79, including the 9 new), `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo deny check`,
  `cargo bench --no-run`, and the MSRV check (`cargo +1.96 check
  --all-targets`) all clean; the `migration/` sub-crate's own
  fmt/clippy/test pass too.

### Added — T-14j: stalled journeys (aging WIP) (2026-09-11)

`GET /api/instances/stalled?idle_days=N` (default 60, echoed): open
instances whose last recorded activity — latest of segment start/end,
step `done_on`, or event `occurred_at` — is older than N days, sorted
most-idle first, each row naming its last-activity source. Complements
`overdue-reviews` (a due date) with an observed-silence test. The
timeout is retroactive (idle-since is the activity time itself, not
when the silence was noticed, per IPPA's `Process.time_out`). Never
grouped by actor. **This is the last of this crate's own twelve
backend T-14 sub-tasks** (T-14a through T-14m). *Correction, added
2026-09-11 alongside T-14l:* T-14 also has a thirteenth, front-end-only
sub-task, T-14l, in the sibling `care-pathway-front-end-with-svelte`
crate, out of this crate's own scope — this entry originally claimed
"the pathway analytics suite is now complete", which was premature; it
became true only once T-14l landed too, the same day.

- `src/instances.rs` (extended, not a new sibling file — a small
  extension of the crate's existing pure instance-lifecycle module,
  not a genuinely separate algorithm): `ACTIVITY_SOURCES` (the closed
  five-entry vocabulary), `LastActivity`, `last_activity()` (folds
  every source into the single most recent, falling back to
  `enrolled_on` — the floor every instance has from the moment it
  exists, so a brand-new instance is never "stalled since forever"),
  `is_stalled()`. 6 new unit tests.
- `src/controllers/instances.rs`: `load_last_activity_inputs` (bulk,
  three bounded queries — segments, steps, events — no N+1) and
  `stalled()`, wired at `GET /api/instances/stalled`.
- **Scope decision:** a recorded review is not a sixth, separate
  source — `POST .../review` already emits an `instance_events` row
  (`kind: "review"`), covered by the generic `event` source.
- **`?idle_days=` falls back to the default** on zero, negative, or
  unparseable input — the same "a tuning knob never errors" convention
  pagination's `?limit=`/`?offset=` already uses, rather than erroring
  like `target_days` does on the standards endpoint.
- **The DB-gated round trip backdates `enrolled_on` directly on the
  model** — the one field none of the activity-recording endpoints
  can set to anything but "now"/"today", which would otherwise make a
  freshly-enrolled instance's own floor mask a deliberately old
  segment's staleness (not a scenario real usage can produce, since
  enrolment always precedes recorded activity). Segment timestamps
  themselves needed no such bypass: `POST .../segments` already
  accepts an explicit `started_at`/`ended_at`.
- **Acceptance:** an instance whose last event was 61 days ago is
  listed at `idle_days=60` and not at 90; an instance with an open
  segment started 5 days ago is not listed; a closed instance is
  never listed — all proven end to end against real Postgres
  (`tests/requests/stalled.rs`'s `stalled_round_trip`), which also
  pins the default `idle_days=60` echo and the per-row
  `last_activity_source`.
- Verified: `cargo fmt --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --lib` (440 passed), `cargo test --
  --ignored` against a real Postgres (70 passed, including 1 new),
  `cargo +1.96 check --all-targets` (MSRV), `cargo deny check`,
  `cargo bench --no-run`.

### Added — T-14i: conformance to the enrolled template (2026-09-11)

Per instance, the steps copied at enrolment (`instance_steps.position`)
against their completion order (`done_on`): skipped steps, adjacent
declared pairs completed out of order, steps completed after closure,
and `escalation` events; a labelled ratio `pairs_in_order /
declared_pairs` with both numbers; a cohort share of fully-conformant
instances. Against the template only — never a discovered model — and
with no penalty for extra events.

- `src/conformance.rs` (new, pure, DB-free): `StepRecord`,
  `PairVerdict` (`in_order`/`inverted`/`skipped` — a pair with either
  endpoint undone verdicts `skipped`, never an inversion, but still
  counts against the fixed structural `declared_pairs` denominator,
  same as a genuine inversion would), `conformance()`,
  `CohortConformance`/`cohort_conformance()` (excludes instances with
  fewer than two declared steps from its own denominator rather than
  counting them either way). 14 unit tests.
- `src/controllers/tba.rs`: `load_step_records`/
  `count_escalation_events` (per instance) and
  `load_conformance_inputs` (cohort, bulk, no N+1), wired into
  `GET /api/instances/{pid}/time-analysis` (a new `conformance` key)
  and `GET /api/care-pathways/{pid}/time-analysis` (a new cohort
  `conformance` share, withheld under the identical suppression
  decision `survival`/`split` already use). **Not** wired into
  `cohort_constraints` — template conformance is not a
  recoverable-time constraint finding.
- Also wires T-14a's own reserved `conformance` journey-feature export
  column (`src/analytics.rs`'s `journey_feature_row`, a compact scalar
  summary — `{"ratio": …, "declared_pairs": …, "pairs_in_order": …,
  "escalation_events": …}` — not the per-pair breakdown the dedicated
  endpoint carries).
- **The DB-gated round trip backdates `done_on`/`closed_on` directly
  on the model.** Both HTTP endpoints that would set these
  (`.../steps/{step}/complete`, the status-transition-to-terminal
  path) always stamp `Utc::now().date_naive()`/today — day-resolution,
  so two calls in one fast test run land on the same date and cannot
  exercise a genuine inversion. `tests/requests/conformance.rs`
  therefore builds each instance through the real
  enrolment/step/event endpoints and only backdates the two fields
  the API itself cannot backdate — the same precedent
  `tests/requests/journeys_seed.rs`/`compliance.rs` already set.
- **Acceptance:** completing steps in template order scores 1.0 with
  zero inversions; reverse order scores 0; a skipped step is reported
  as skipped, not as an inversion; an instance with one declared step
  reports `null` (no pairs) with the reason — all proven end to end
  against real Postgres (`conformance_round_trip`), plus escalation
  events and after-closure flagging. The cohort share
  (`cohort_conformance_share_round_trip`) clears the default
  suppression floor at exactly five instances and confirms
  `constraints` carries no `conformance` key.
- Verified: `cargo fmt --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --lib` (434 passed), `cargo test --
  --ignored` against a real Postgres (69 passed, including 2 new),
  `cargo +1.96 check --all-targets` (MSRV), `cargo deny check`,
  `cargo bench --no-run`.

### Added — T-14h: journey data-quality and missingness report (2026-09-11)

`GET /api/care-pathways/{pid}/data-quality`
(`?status=&from_anchor=&to_anchor=`): per cohort, the share of
instances with no segments, an open segment past closure, a terminal
status with no clock stop, `done_on` before `enrolled_on`,
out-of-order step completion, segments clipped by the clock, coverage
below the floor, and anchors unreached — eight codes in a closed
vocabulary (BNSSG's `bad_date` 1–5, generalised) — plus per-stage
missingness percentage and entropy across instances. The report is
the finding; it never imputes.

- `src/data_quality.rs` (new, pure, DB-free): `DQ_CODES` (matching
  T-14m's `DEFECT_CODES` name-for-name), eight `has_*` detectors
  reusing already-resolved facts (`tba::Clock`, `tba::clip`, the
  cohort's own coverage ratio, T-14d's `StageAnchor`s) rather than
  re-deriving them, `binary_entropy_bits` (Shannon entropy of a
  per-stage present/absent Bernoulli variable, peaking at 1 bit at
  p=0.5), and `build_report`.
- `src/controllers/data_quality.rs` (new): the HTTP surface, gated
  like the sibling cohort views (no record-level ABAC, the blanket
  guard only — an aggregate count report, not a bulk pull of instance
  rows). Reuses T-14d's anchor-pair parser, refactored to
  `resolve_anchor_pair_raw` so both controllers share one parser;
  `build_report` takes that function's full
  `Result<Option<(&str,&str)>, &'static str>` directly, consolidating
  "no pair requested" vs. "a pair was requested but did not parse"
  into the one `anchor_note` field rather than a second top-level key.
- **Scope decision:** missingness is reported per **stage** only (the
  closed `tba::STAGES` vocabulary), not per field — the spec text
  names no field list, and inventing one would be an unstated
  assumption this crate's discipline refuses.
- **Two real generator bugs found and fixed**, not this crate's own:
  T-14m's generator (`src/data/journeys.rs`) had never been exercised
  end to end before this task; doing so for real surfaced (1) a
  defect's own injected one-hour segment could itself be clipped by
  the *base* clean instance's untouched random clock, since the
  shortest possible base segment is 15 minutes with a zero-length gap
  — fixed by a new `widen_clock_stop_past` helper that widens (never
  shrinks) a closed instance's `clock_stop_at` to comfortably contain
  the injected segment; and (2) `terminal_without_clock_stop` cleared
  `closed_on` alongside `clock_stop_at`, landing on the rarer
  double-missingness "as of now" clock fallback rather than its
  primary "closed_on" one — which incidentally tripped
  `coverage_below_floor` on every seed tried — fixed by setting
  `closed_on` to the day after the journey's own last segment activity
  (day-resolution, so a full day past, not merely past, to avoid
  reintroducing a "midnight before the segment's own time-of-day" trap).
- **`segment_clipped_by_clock` and `open_segment_past_closure`
  genuinely overlap by design, not by residual bug:** an open segment
  on a terminal instance is clipped once its effective end is bounded
  by "as of now" rather than the clock's own stop — exactly
  `has_segment_clipped_by_clock`'s own stated rule, applied to a real
  case. The dedicated `open_segment_past_closure` instance legitimately
  fires both codes.
- **The acceptance text's "each code exactly once per defect" is
  verified per defect in isolation**, not across one shared
  eight-defect cohort: several defects are, by construction, also
  low-coverage or clock-clipped journeys, which no fixed seed can
  reliably keep apart across every code at once. Each code's own test
  builds a fresh one-instance cohort (`n=0`, `defects=[code]`).
- **Acceptance:** proven end to end against real Postgres
  (`tests/requests/data_quality.rs`) — this is the **first T-14 task
  to actually exercise T-14m's generator** (`journeys:seed`) rather
  than a hand-built fixture. Pure unit tests in `src/data_quality.rs`
  (15) cover every detector in isolation, the entropy function's
  boundary and peak values, and the report's own row/share/
  `anchor_note` shape.
- Verified: `cargo fmt --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --lib` (23 new/changed tests across
  `data_quality`/`data::journeys`, all passing), `cargo test --
  --ignored` against a real Postgres (67 passed, including 3 new),
  `cargo +1.96 check --all-targets` (MSRV), `cargo deny check`,
  `cargo bench --no-run`.

### Added — T-14g: cohort attrition record (CONSORT) (2026-09-11)

`attrition` on cohort `time-analysis` and `constraints`: a CONSORT-style
ordered trail of `{label, operation, instances, parent}` steps
explaining the denominator inside the response, rather than in a log.

- `src/tba.rs`: `AttritionStep`, `ATTRITION_STEP_LABELS` (the closed,
  ordered six-label vocabulary — `enrolled_on_pathway`,
  `status_filter`, `window`, `degenerate_clock`, `coverage_floor`,
  `suppression`), `ATTRITION_RULE_PARENT` (`rule_filter` forks from
  `coverage_floor`, making it `suppression`'s sibling, not its child),
  `attrition_trail()` (the base six steps over already-computed
  counts — no I/O), and `attrition_rule_branch()` (the
  `rule_filter`/`matched`/`complement` fork, appended when a T-14f
  split is active).
- `src/controllers/tba.rs`: `cohort_query()` (extracted from
  `load_cohort` so a *counting* query and the *loading* query can
  never silently diverge), `attrition_counts()` (two unbounded
  `COUNT` queries — deliberately not `instances.len()`, which is
  capped at `MAX_COHORT_INSTANCES` and would understate the true
  population on a large pathway), `build_attrition()`, wired into
  both endpoints.
- **Deviation, disclosed rather than silently invented:** `window`,
  `degenerate_clock`, and `coverage_floor` are steps this crate has no
  exclusion logic for yet, and this task adds none. `window`: no
  date-window parameter exists on these endpoints. `coverage_floor`:
  no coverage-based exclusion exists — a genuine open design question
  left to T-14h, which already lists it as one of its own reportable
  codes, rather than invented here as a side effect of a reporting
  task. `degenerate_clock` **discloses** the count of instances whose
  clock is not strictly forward (`tba::analyze`'s own `reason:
  Some(_)` case) **without excluding them** — they stay in
  `cohort`/`compliance`/`survival` exactly as they always have, so
  this task changes no existing figure, only what is now visible
  about a real, pre-existing gap (such an instance was silently
  contributing a fabricated `0`-day lead time to the percentile
  distribution). All three steps report `instances` unchanged from
  the step before them.
- **Deferred, not attempted:** "category sets frozen at step 0"
  (padding `by_stage`/`by_waste` with zero-count entries for a
  category present in the wider pool but absent from a narrower split
  side) is real spec text but untested by this task's own three
  acceptance bullets, and is a nontrivial change to `tba::cohort`'s
  existing category emission that deserves its own review rather than
  riding along with this task.
- Tests: 7 new pure `src/tba.rs` unit tests targeting each acceptance
  bullet directly — enumerating every declared step label and
  asserting each appears (with no undeclared extras), the parent
  chain, a step that excludes nobody still appearing (for all three
  currently-inert steps), the degenerate-clock count disclosed without
  excluding anyone, the suppression step's wording tracking the
  floor, the rule branch forking `matched`/`complement` from the same
  `rule_filter` parent, and the last step's instances matching the
  analysed n for both the unsplit trail and each rule-branch leaf
  independently (`cargo test --lib`: 405, up from 398). A DB-gated
  round trip (`tests/requests/tba.rs`'s `cohort_attrition_round_trip`)
  proves a real `?status=` count change (6 enrolled, 3 after an
  `open`/`closed` filter), a real degenerate-clock instance
  (deliberately future-dated then closed) disclosed by count without
  being excluded, and the rule-branch's `matched`/`complement` leaves
  matching `split`'s own counts exactly, all against real Postgres.
- Verified clean: `cargo fmt --check`, `cargo clippy --all-targets --
  -D warnings`, `cargo test --lib`, the DB-gated suite, `cargo +1.96
  check --all-targets` (MSRV), `cargo deny check`, `cargo bench
  --no-run`.

### Added — T-14f: rule-based cohort splits and the paired comparison (2026-09-11)

`?contains=`/`?excludes=`/`?compare=` on cohort `time-analysis` and
`constraints`: split a cohort by a predicate rule and, optionally,
report the complement alongside it, in the same shape the unsplit
response already carries.

- New `src/split.rs` (named `split`, not `rules` — `crate::instances`
  is already aliased `rules` throughout the controller layer):
  `Predicate` (parses `type:value`, validating against a closed
  vocabulary where one exists — `tba::STAGES`/`WASTES`,
  `instances::URGENCY_LEVELS`/`OUTCOMES`/`EVENT_KINDS` — and accepting
  any string for `step`/`setting`, which are free-form), `Features`
  (built from the same `analytics::SegmentInput`/`StepInput`/
  `EventInput` rows T-14a's event-log codec already loads), `Rule`
  (`contains` is AND, `excludes` is none-of; naming neither is the
  identity rule), `partition`, and `split_table` — **the first real
  caller of T-14k's own `suppression::Table`/`decide` primitive**,
  which had stood ready but unused since T-14k landed.
- `src/controllers/tba.rs`: `load_features` (three bounded queries:
  segments, steps, events — no team-role lookup, unlike T-14a's
  four-query loader), `resolve_rule` (`422` on a malformed or
  unrecognised predicate), `SplitPlan`/`resolve_split` (partitions the
  cohort; decides per-side detail suppression via `split_table` when
  `compare=true`), `split_payload`/`split_payload_constraints`. Wired
  into `GET /api/care-pathways/{pathway}/time-analysis` and
  `.../constraints` as a new `split` key — absent entirely, never a
  `null` placeholder, when the query names neither `contains=` nor
  `excludes=`, or when the *unsplit* cohort is itself already below
  the suppression floor.
- **The bare instance count is never withheld, only detail is**
  (matching this family's existing scalar-suppression convention).
  `split.matched.instances`/`split.complement.instances` are always
  published; `decide()`'s verdict on the two-cell table governs only
  whether that side's `cohort`/`compliance`/`survival` (or `findings`)
  render. This still closes a real gap: those blocks carry additive
  sums (`by_stage`, `by_waste`) that would let a withheld side's sums
  be recovered as `unsplit − complement` if the complement's own sums
  stayed visible otherwise.
- **Deviation, disclosed:** only `time-analysis` and `constraints`
  accept the new parameters. `process-map` and `variants` already
  carry their own, differently-shaped suppression (per node/edge; per
  variant) and their own notion of "compare" would need its own design
  pass, so wiring the same contract onto them is a documented
  follow-up, not attempted here. `data-quality` (T-14h) does not exist
  yet either (since landed the same day, and does not accept these
  params either — a per-instance detector aggregate, not a cohort
  split).
- `setting:<s>` compares against the pathway's *lowercased* care
  setting (`controllers::exports::care_setting_string`, made
  `pub(crate)` and reused rather than duplicated) —
  `"Outpatient"` → `setting:outpatient` — confirmed by reading the
  existing derivation, not guessed.
- Tests: 8 new pure `src/split.rs` unit tests (predicate
  parsing/rejection against each closed vocabulary, the identity rule,
  contains-is-AND/excludes-is-none-of, the partition's
  sum-and-exactly-once invariant, and `split_table` under all three
  suppression shapes, reusing `suppression::decide` directly rather
  than re-testing its own property tests) (`cargo test --lib`: 398, up
  from 390). Two DB-gated round trips
  (`tests/requests/tba.rs`'s `rule_based_cohort_split_round_trip` and
  `_suppression_round_trip`) prove the sum invariant, determinism
  under a repeated identical filter, no `split` key without a filter,
  a `422` on a malformed predicate, and — the core T-14k scenario — a
  lone 2-instance matched side recruiting a 6-instance complement that
  would otherwise individually clear the floor, all against real
  Postgres.
- Verified clean: `cargo fmt --check`, `cargo clippy --all-targets --
  -D warnings`, `cargo test --lib`, the DB-gated suite, `cargo +1.96
  check --all-targets` (MSRV), `cargo deny check`, `cargo bench
  --no-run`.

### Added — T-14e: censoring-aware cohort statistics (2026-09-10)

A Kaplan–Meier survival estimate over cohort time-analysis, treating
every open instance as right-censored instead of `?status=all`'s own
mixing of a closed lead time with a still-running one.

- `src/tba.rs`: `Observation` (`time_ms`, `event`), `close_observation()`
  (status + the `discontinued` parameter drive event vs. censor;
  `time_ms` is `lead_time_ms` either way), `anchor_observation()`
  (reuses T-14d's own `from_anchor`/`to_anchor` pair; `None` when
  `from_anchor` was never reached — excluded outright, never assigned
  an arbitrary time zero), `KmStep`/`KaplanMeier`/`kaplan_meier()` (the
  estimator: ties grouped into one step, `median_ms`/`p90_ms` read off
  at survival `≤ 0.50`/`≤ 0.10` — matching this crate's existing
  nearest-rank `percentile` convention exactly when there is no
  censoring, pinned by test — or `null` with reason
  `curve_did_not_reach`), `LogRank`/`log_rank()` (a two-sample
  Mantel–Haenszel test), and a hand-rolled `erf`/`erfc` (Abramowitz &
  Stegun 7.1.26 rational approximation) rather than a new statistics
  dependency.
- `src/controllers/tba.rs`: `Survival`, `resolve_discontinued()`
  (`event` default | `censor`, `422` on anything else),
  `survival_analysis()`, wired into
  `GET /api/care-pathways/{pathway}/time-analysis` as a new `survival`
  block — `time_to_close` always present, `time_to_anchor` present
  only when a recognised `from_anchor`/`to_anchor` pair resolves.
  Withheld under the identical suppression decision as the percentile
  detail, never a separate one.
- **Deviation, disclosed rather than silently worked around:** the
  log-rank test has no HTTP surface. There is no cohort-splitting
  mechanism in this crate to hand it two real sides from a live
  request — that is T-14f's job, not yet landed. `log_rank` is
  implemented, documented, and unit-tested against its own literal
  acceptance bullet with two hand-built groups; it is "ready for it,
  not wired to it", the same posture `src/suppression.rs` already
  states for its own still-unused 2-D breakdown primitive.
- Tests: 12 new pure `src/tba.rs` unit tests targeting each acceptance
  bullet directly, including a 500-seed property test (a hand-rolled
  SplitMix64 generator, matching this crate's existing precedent
  rather than a new `rand`/`proptest` dependency) proving the survival
  curve is non-increasing and bounded in `[0, 1]` (`cargo test --lib`:
  390, up from 378). A DB-gated round trip (`tests/requests/tba.rs`'s
  `censoring_aware_survival_round_trip`) proves time-to-close under
  both `discontinued` modes, time-to-anchor excluding an instance that
  never reached `from_anchor`, the absent `time_to_anchor` block when
  no anchor pair is named, the `422` on an unrecognised `discontinued`
  value, and the suppression withholding, all against real Postgres.

### Added — T-14d: stage anchors, delay decomposition, and anchored standards (2026-09-10)

Per-instance `anchors`/`delays`, and cohort compliance scored against a
named two-stage interval instead of the whole clock.

- `src/tba.rs`: `StageAnchor` (`stage`, `first_started_at_ms`),
  `anchors(segments)` (first-reached timestamp per `STAGES` value,
  `None` if never reached), `Delay` (`from_stage`, `to_stage`,
  `delay_ms`, `reason`), `delays(anchors)` (adjacent-pair differences,
  clamped at zero, with `reason` `from_stage_unreached` /
  `to_stage_unreached` when either side is unreached),
  `anchor_interval(anchors, from, to)` (an arbitrary, not-necessarily-
  adjacent named pair — `referral` to `treatment` is as valid as
  `referral` to `triage`). `InstanceAnalysis` gains `anchors`/`delays`
  fields, computed in `analyze()`. `Standard` gains
  `from_anchor`/`to_anchor: Option<&'static str>` (every entry stays
  `None`/`None` except `cancer_fds_28_days`, which now declares
  `referral`→`diagnostics` — the one standard whose own clinical
  definition names a two-stage interval, per its own citation note).
  `Compliance` gains `unreached: usize` (a **third verdict** — never
  compliant, never a breach, excluded from `within`/`breached` but
  always counted) and `anchor_note: Option<String>`. New
  `anchored_compliance(intervals_ms, …)`, `compliance()`'s
  generalisation over `&[Option<i64>]`.
- `src/controllers/tba.rs`: `CohortQuery` gains `from_anchor`/
  `to_anchor`. `score_compliance` dispatches with this precedence,
  most to least specific: (1) an explicit, valid query pair always
  wins, even over a standard's own declared anchor; (2) naming neither
  falls through to the requested standard's own anchor pair if it
  declares one (`?standard=cancer_fds_28_days` alone now scores
  anchored, with no anchor query at all); (3) neither the query nor
  the standard declaring one leaves whole-clock — today's behaviour —
  untouched, which is every standard except `cancer_fds_28_days`. A
  query pair that fails validation (only one side given, or a name
  that is not a `STAGES` value) never silently reverts to a standard's
  own anchor — it always falls all the way to whole-clock, with
  `compliance.anchor_note` disclosing why rather than approximating.
- `src/analytics.rs`: T-14a's own reserved `journey_features` export
  column `anchors_delays` is wired in this change — a JSON-encoded
  `{"anchors": …, "delays": …}` cell, computed straight from the same
  `InstanceAnalysis` `journey_feature_row` already builds from, since
  this is a per-instance property with no cohort context needed
  (unlike T-14c's `variant` column, which needs the whole cohort's
  pipeline and stays `null`). Beyond this task's own literal scope,
  but the column existed for exactly this.
- Tests: 6 new pure `src/tba.rs` unit tests targeting each acceptance
  bullet directly — `anchors_report_first_reached_per_stage_null_if_never_reached`,
  `anchors_take_the_earliest_segment_when_a_stage_is_revisited`,
  `delays_report_adjacent_pair_differences_with_a_reason_when_unreached`,
  `delays_never_go_negative_even_if_a_later_stage_starts_first`,
  `anchor_interval_spans_non_adjacent_stages_and_clamps_out_of_order`,
  `anchored_compliance_scores_the_interval_and_reports_unreached` (the
  literal 20-day-inside-100-day acceptance example) — plus an extended
  `the_standards_catalogue_is_well_formed` pinning that only
  `cancer_fds_28_days` declares an anchor and every other entry is
  unchanged, and an extended `journey_feature_row_derives_from_the_analysis`
  in `src/analytics.rs` pinning the wired `anchors_delays` cell
  (`cargo test --lib`: 378, up from 372). A DB-gated round
  trip (`tests/requests/tba.rs`'s `anchored_compliance_round_trip`)
  proves an explicit `?from_anchor=&to_anchor=` pair, the
  `cancer_fds_28_days` catalogue-driven default, an explicit pair
  overriding that default, and the disclosed fallback on an
  unrecognised or one-sided pair, all against real Postgres.
- **Deviation from the acceptance text's literal reading:** only
  `cancer_fds_28_days` declares a real anchor pair; the other five
  standards stay `None`/`None`. Each of those five is genuinely a
  whole-journey or decision-to-treatment measure, not a named
  two-stage interval this vocabulary can express faithfully —
  declaring one for them would have been a guess, not a verified fact.
- **Known gap, out of scope:** anchored compliance is not separately
  suppression-gated (a pre-existing gap shared with the whole-clock
  compliance figure, not introduced by this change).

### Added — T-14c: journey variants (pathway strings) (2026-09-10)

`GET /api/care-pathways/{pathway}/variants?status=&min_segment_days=
&collapse_gap_days=&combination_window_days=&min_post_combination_days=
&filter=&max_path_length=` — transforms each instance's segments into
a compact pathway string through a `TreatmentPatterns`-derived,
named/defaulted/echoed parameter chain, then aggregates the cohort
into a frequency/coverage Pareto plus per-position duration quantiles.

- New `src/variants.rs` (DB-free, pure, 12 unit tests): `Era`,
  `eras_from_segments`, `combine_overlaps`/`decompose_pair` (the
  FRFS/LRFS overlap resolution — the two shape names and their
  geometric meaning confirmed against `TreatmentPatterns`' own CRAN
  documentation via web search, not guessed), `build_variant` (the
  full 7-step pipeline), and `summarize_variants` (the Pareto + line
  quantiles, with the suppression floor an explicit parameter, never
  read from the environment, so the module stays pure). Tests target
  each acceptance bullet directly:
  `frfs_overlap_becomes_three_intervals`/`lrfs_overlap_becomes_three_intervals`,
  `overlap_at_or_above_the_window_combines_canonically` (`b+a ≡ a+b`),
  `a_post_combination_stub_disappears`,
  `changes_collapses_consecutive_duplicates_all_does_not`,
  `coverage_sums_to_one_and_suppression_is_disclosed` — plus
  `three_way_overlap_converges_to_a_plus_b_plus_c` and
  `a_short_combination_era_survives_the_stub_floor`, beyond what the
  acceptance text itself named.
- **A design decision found while writing the request test**: a
  combination era (its label contains `+`) is exempt from the
  `min_post_combination_days` floor. Applying that floor uniformly
  would delete a real (if short) `a+b` co-occurrence — the floor's
  name is "post-combination," what is left *around* a combination,
  not the combination block itself.
- `src/controllers/tba.rs`: the `variants_endpoint` handler, query
  parsing with per-field defaults, and JSON assembly echoing every
  parameter back verbatim (IPPA's `run_sens.py` sensitivity sweep,
  adopted as a rule — echo the parameters — rather than a dedicated
  endpoint). No `?mode=` knob, unlike the T-14b/T-14k cohort
  endpoints: a suppressed variant is always folded into
  `suppressed_instances`, never listed individually.
- `src/openapi.rs`: a new `variants_paths()` function (split out to
  stay under the crate's line-count lint) documenting the endpoint and
  its seven query parameters.
- `tests/requests/tba.rs`: `variants_round_trip` — five instances
  sharing one combined variant (`?combination_window_days=1`
  override, confirming the params round-trip through the query
  string), an unrecognised `filter` (`422`), and a sixth instance
  whose unique journey gets suppressed, folded into
  `suppressed_instances`, while the five-instance majority variant's
  share stays exactly `1.0` — the renormalisation property proved
  over HTTP, not just in the pure unit test.
- Verified: `cargo fmt --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --lib` (372, up from 360), the DB-gated suite
  (59 request tests, up from 58), `cargo +1.96 check --all-targets`
  (MSRV), `cargo deny check`, and `cargo bench --no-run` all clean. No
  new dependency, no new migration.

### Added — T-14b: directly-follows process map (2026-09-10)

`GET /api/care-pathways/{pathway}/process-map?level=stage|step&status=&mode=`
— nodes and edges derived on read from the instance layer, never a
discovered model, for a bupaR/PM4Py/ehrapy user (or the T-14l
front-end views, unbuilt) to consume.

- `src/analytics.rs` (extended, DB-free, +7 unit tests): `ActivityStep`,
  `process_map_sequence_from_segments`/`_from_steps` (bookended with
  `start`/`end` pseudo-nodes; self-loops kept, never collapsed), and
  `build_process_map` (nodes: activity, instance count, occurrence
  count, median duration where the activity has one; edges: from, to,
  instance count, occurrence count, median + p90 gap in days). Two
  scope decisions from the spec text, documented rather than silent:
  edges carry both `instance_count` and `occurrence_count` (a
  self-loop makes them diverge, and "edge counts sum to the
  transition count" is only literally true of the occurrence count);
  and the gap between two activities is measured end-of-first to
  start-of-second (reusing TBA's own "idle time between segments"
  concept), not start-to-start, so an activity's own duration is never
  double-counted as transition time.
- `src/controllers/tba.rs`: the `process_map` handler, two small bulk
  loaders (`load_segment_inputs`/`load_step_inputs`, one query each,
  no N+1), and `render_process_map_entry` applying T-14k's
  `is_suppressed`/`Mode` **per node/edge** — a rarely-visited activity
  stays withheld even inside an otherwise-large, unsuppressed cohort,
  which is a genuinely different threshold from the cohort-level
  suppression `cohort_time_analysis`/`cohort_constraints` apply, and
  is exercised directly by the request test rather than assumed.
- `src/openapi.rs`: a new path entry (`level`/`status`/`mode`
  parameters), added to both the existing coverage test and the
  `mode`-parameter test alongside the sibling cohort endpoints.
- `tests/requests/tba.rs`: `process_map_round_trip` — both levels, an
  unrecognised `level` (`422`), `?mode=remove`, and the per-node-vs-
  per-cohort suppression distinction: a 5-instance cohort where only
  one instance ever reaches `treatment`/`review`, so those stay
  withheld while `triage`/`consent` (visited by all five) render
  normally in the same response.
- Verified: `cargo fmt --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --lib` (360, up from 353), the DB-gated suite
  (58 request tests, up from 57), `cargo +1.96 check --all-targets`
  (MSRV), `cargo deny check`, and `cargo bench --no-run` all clean. No
  new dependency, no new migration.

### Added — T-14k: disclosure control, modes and marginals (2026-09-10)

Generalises the small-cohort floor `cohort_time_analysis` already
applied (TBA-10) into one shared, deployment-configurable module, and
closes a real gap: `cohort_constraints` previously returned findings
unsuppressed at **any** cohort size.

- New `src/suppression.rs` (DB-free, pure, 11 unit tests):
  - `min_cell_count()` / `CARE_PATHWAY_MIN_CELL_COUNT` — the floor,
    default 5, **raisable only** (a lower or garbage env value falls
    back to the default rather than weakening protection).
  - `is_suppressed(n)` — the scalar case both cohort endpoints use.
  - `Mode::Withhold` (default: `null` + reason) and `Mode::Remove`
    (drop the key), parsed from a new `?mode=` query param on both
    endpoints.
  - `Table` / `Partition` / `decide()` / `render()` — a generic
    stratified-table primitive with **secondary suppression**: when a
    declared partition (a row, a column, or any group summing to a
    published margin) is left with exactly one suppressed cell, one
    more (the smallest remaining visible one) is suppressed too,
    repeated to a fixed point, so a withheld cell can never be
    recovered as `margin − Σ(visible siblings)`. Proven by a 500-seed
    property test over randomly generated row × column tables — a
    hand-rolled `SplitMix64`, not a new `proptest` dependency, same
    choice as T-14m's generator and for the same reason. No genuinely
    stratified 2-D breakdown exists in this crate yet (that's T-14f,
    unbuilt); this is built ready for it.
- `src/controllers/tba.rs`: `cohort_time_analysis` now uses the shared
  `is_suppressed`/`Mode` instead of the old hardcoded
  `MIN_COHORT_FOR_PERCENTILES` const; `cohort_constraints` gains the
  same suppression it never had — a cohort below the floor now
  withholds `findings` (a finding computed over one instance can
  describe that patient's journey precisely). Both report
  `suppressed` and honour `?mode=`.
- `src/openapi.rs`: a new `export_paths()` function documents T-14a's
  two export endpoints, which had **no** `OpenAPI` entry at all (found
  rolling this task) — the same class of gap `instance_paths()`'s own
  doc comment already names for an earlier instance, closed the same
  way. Both cohort endpoints' entries gained the `mode` parameter.
- `tests/requests/tba.rs`: updated the existing round trip for the new
  (correct) `cohort_constraints` suppression at `n = 1`, added
  `?mode=remove` coverage for both endpoints, and — reusing the
  5-instance cohort `the_flow_gauges_publish_only_what_may_be_published`
  already builds for its own floor — confirmed both endpoints stop
  suppressing once the cohort clears it.
- `flow_metrics.rs`'s own independent floor
  (`CARE_PATHWAY_FLOW_METRICS_MIN_COHORT`) is deliberately **not**
  migrated to this module: it already satisfies the same principle
  independently, and unifying the env var would be a breaking
  configuration change for a deployment that already set it.
- Verified: `cargo fmt --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --lib` (353, up from 341), the DB-gated suite
  (57 request tests, unchanged count — this task edits existing tests
  rather than adding new ones at that layer), `cargo +1.96 check
  --all-targets` (MSRV), `cargo deny check`, and `cargo bench --no-run`
  all clean. No new dependency, no new migration.

### Added — T-14m: seeded synthetic journey cohorts (2026-09-09)

A new `journeys:seed` CLI task and its pure generator, so the T-14
pathway-analytics test suite (T-14a above and every still-unbuilt
sibling) has deterministic fixture data to build on:

```sh
cargo loco task journeys:seed pathway:<pid>
cargo loco task journeys:seed pathway:<pid> n:50 seed:7 open_share:0.3
cargo loco task journeys:seed pathway:<pid> defects:all
cargo loco task journeys:seed pathway:<pid> defects:no_segments,steps_out_of_order
```

- New `src/data/journeys.rs` (DB-free, pure, unit-tested): generates a
  cohort of `GeneratedInstance`s — segments, steps, events, and a
  care team — from a `SeedParams` (n, seed, `open_share`, `defects`).
  Every `subject_ref` / `member_ref` / `location_ref` carries a fixed,
  recognizably-fake byte prefix (`facade50`/`51`/`52`) rather than an
  ordinary-looking random UUID. A clean instance satisfies every
  `spec/time-based-analysis.md` §5.1 segment invariant by construction
  (positive durations, waste iff unnecessary, at most one open
  segment). `defects:` injects exactly one of seven closed-vocabulary
  conditions per requested code (`no_segments`,
  `open_segment_past_closure`, `terminal_without_clock_stop`,
  `step_done_before_enrolled`, `steps_out_of_order`,
  `segment_clipped_by_clock`, `coverage_below_floor`) — an eighth,
  "anchors unreached", awaits T-14d's stage-anchor configuration and
  is documented as deferred, not silently missing. The pseudo-random
  source is a hand-rolled `SplitMix64` (twenty lines), not the `rand`
  crate: reproducibility across `rand` versions isn't part of that
  crate's own guarantee, and a fixture-only dependency (plus a new
  `compliance/soup.tsv` row — this crate is the family's SOUP-register
  reference) wasn't worth it. 10 unit tests, including
  `same_seed_produces_byte_identical_output` (the load-bearing
  property) and `each_defect_produces_its_named_condition`.
- New `src/tasks/journeys_seed.rs`: the thin impure layer that persists
  whatever the generator returns, inside one transaction. `n`/`seed`/
  `open_share` parse with sensible defaults (10/42/0.2); `defects:all`
  or a comma list; an unknown pathway, a bad numeric argument, or an
  unknown defect code is refused rather than silently defaulted.
- `tests/requests/journeys_seed.rs`: a live round trip against a real
  Postgres — seeds a pathway, runs the task with 6 clean + 2 defect
  instances, and confirms the database actually holds 8 instances,
  that the `no_segments` defect instance really has no segments, and
  that every persisted `subject_ref`/`member_ref` carries its
  synthetic-fake prefix. Plus every bad-argument path.
- Verified: `cargo fmt --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --lib` (341, up from 329), the DB-gated suite
  (57 request tests, up from 55), the MSRV check (`cargo +1.96 check
  --all-targets`), `cargo deny check`, and `cargo bench --no-run` all
  clean. No new dependency, no new migration.

### Added — T-14a: event-log and journey-feature bulk export codecs (2026-09-09)

Two new pathway-scoped export endpoints,
`GET /api/care-pathways/{pathway}/export/{event-log,journey-features}
?format=csv|jsonl&status=open|closed|all`, so a bupaR / PM4Py / ehrapy
user can pull the instance layer as a proper event log or per-journey
feature vector without a bespoke query — spec `13-tasks.md` T-14a
(`agents/share/pathway-analytics-triage`-triaged 2026-09-03). Landed
ahead of T-14a's own suggested order, since the two codecs need none
of the still-unbuilt sibling tasks (T-14b–T-14m) to be genuinely
useful now, provided the gaps that remain are documented rather than
silent (see spec `13-tasks.md` T-14a for the full list of scope
deviations — no `masking_profile` knob, a synchronous v1 rather than a
T-10 job, three deferred columns, a deferred DFG cross-check).

- New `src/analytics.rs` (DB-free, pure, unit-tested): `EventLogRow`
  and `JourneyFeatureRow`, their CSV (hand-rolled, RFC 4180 minimal
  escaping — no new `csv` dependency) and JSONL renderers, and the
  builders (`event_log_rows`, `journey_feature_row`) that produce them
  from plain, already-loaded inputs. `journey_feature_row` builds
  directly from a `tba::InstanceAnalysis`; `censored` is
  `clock.running`, the one part of T-14e (right-censoring) buildable
  without that task's own Kaplan–Meier machinery. Thirteen unit tests,
  including two that seed an instance with a `subject_ref` and an
  actor URN and assert neither ever appears in either codec's
  rendered output — the acceptance criterion that matters most,
  pinned directly rather than left to code review.
- New `src/controllers/exports.rs`: loads the pathway's cohort
  (reusing `controllers::tba::{load_cohort, analyze_cohort}`) plus
  every segment/step/event/team-membership row in four bounded
  queries (no N+1), resolves each segment's `actor_ref` to its
  recorded team **role** (never the raw URN — falls back to `None`,
  never the ref, when the actor is not a team member), and renders the
  requested format. Gated as `Action::Destructive` (mirroring the
  `continues_as` bulk-pull precedent in
  `agents/share/cross-service-linking.md` §10.2) and audited as a
  disclosure (`disclosure::action::EXPORT`) on every call.
- `tests/requests/exports.rs`: a live HTTP round-trip against a real
  Postgres — seed a pathway, enrol an instance, record a segment with
  an actor, a team member, and an event; pull both codecs in both
  formats; assert `200`, the right `Content-Type`
  (`text/csv`/`application/x-ndjson`), the actor resolves to its team
  role, the instance pid appears as `case_id`, and neither the seeded
  `subject_ref` nor any `person:`/raw-actor URN ever appears in the
  body. Plus a `422` on an unrecognised `?format=` and a `404` on an
  unknown pathway.
- Verified: `cargo fmt --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --lib` (329, up from 318), the DB-gated suite
  (`scripts/ci-check.sh test-db`, 55 request tests including the new
  one), the MSRV check (`cargo +1.96 check --all-targets`), `cargo
  deny check`, and `cargo bench --no-run` all clean. No new
  dependency, no new migration — every table this reads already
  existed.

### Fixed — two container-boot defects, found rolling the T-28o runbook exercise here (2026-09-07)

Same class of defect found writing
[`agents/share/runbooks/first-deployment.md`](../../agents/share/runbooks/first-deployment.md)
against project-portfolio-management-service, confirmed here and fixed:
(1) `config/production.yaml`'s dead loco JWT `auth:` block (`secret:
{{ get_env(name="JWT_SECRET") }}`, no `default`) crashed boot with the
env var unset, for a value this crate reads nowhere (`loco-rs` built
without the `auth` feature; PASETO, never JWT) — removed entirely
(`Config.auth` is `Option<Auth>`). (2) `Dockerfile` never `COPY`'d the
`entity-ref` sibling path dependency at all — added 2026-08-24 for the
`continues_as` journey-link write side, **after** this Dockerfile's
2026-08-03 verification, so the two silently diverged: `cargo build
--release --bin care-pathway-service` failed with "failed to read
/app/link/entity-ref-rust-crate/Cargo.toml". Both fixed and
re-verified: `podman build` from the repo root, `db migrate` against a
real Postgres, all migrations (including `m20260824_000015_entity_links`)
applying clean.

### Fixed — tantivy 0.26 `TopDocs` no longer implements `Collector` directly (2026-09-07)

Bumping `tantivy` 0.22 → 0.26 broke both `Searcher::search` call sites
in `src/search/mod.rs`: `TopDocs` dropped its direct `impl Collector`
in favour of requiring an explicit ordering call (`.order_by_score()`,
…) that returns a value which does implement `Collector`. Both sites
destructure `(_score, addr)` from the result, exactly matching
`order_by_score()`'s `Vec<(Score, DocAddress)>` fruit type (one site
combines it with `Count` in a tuple collector), so the fix is
`TopDocs::with_limit(n)` → `TopDocs::with_limit(n).order_by_score()`
at each site. No behaviour change. The same PR also bumped the dev-only
`base64` 0.22 → 0.23, which needed no code change.

Verified: `cargo build --all-targets` (main crate and `fuzz/`), `cargo
test --lib` (318 passed), `cargo clippy --all-targets -- -D warnings`,
`cargo fmt --check`, `cargo deny check` all clean.

### Fixed — doc drift: stale "check-duplicates has no search-backed blocking yet" comments (2026-09-06)

`CHECK_DUPLICATES_SCAN_CAP`'s doc comment, the `check_duplicates`
handler's own doc comment, the `search` handler's doc comment, and
`fhir.rs`'s `FHIR_SEARCH_SCAN_CAP` cross-reference (`src/controllers/care_pathways.rs`,
`src/controllers/fhir.rs`) all still described `check-duplicates` as
an in-memory scan with "no search-backed candidate blocking yet" and
`search` as `ILIKE`-backed — both true when spec §13 T-6 was still
open, neither true since T-6's Tantivy + search-blocked-candidates
rollout landed. `check_duplicates` blocks on `crate::search::engine().candidates(...)`
and `search` calls `crate::search::engine()...search_page(...)`
directly; confirmed by reading both handlers. `CHECK_DUPLICATES_SCAN_CAP`
is no longer read by any handler — kept only because a unit test pins
its historical value. No behaviour change; corrected the comments to
match the code they describe. See `spec/13-tasks.md` T-6, updated in
the same pass.

### Fixed — doc drift: stale MSRV 1.95/N-3 reference (2026-09-06)

`Cargo.toml` already declares `rust-version = "1.96"` (matching
`ci/msrv.txt` and the repository's current **N-2** policy), but the
`[0.2.0] - 2026-08-27` entry below still says `"1.95"` and
"current-stable-minus-three" — the policy in effect when that entry
was written, since tightened. That entry is left as-written (a dated
record of what was true then); this entry is the correction, matching
the pattern already used for course-service (T-29) and
authentication-verifier (AV-3). No behaviour change — `Cargo.toml`,
`ci/msrv.txt`, and `scripts/ci-check.sh msrv` already agreed on 1.96
before this change.

### Fixed — `list`/`search`/`check-duplicates` could disclose a pathway the caller's direct read denies (CP-T2)

`GET /{pid}` and `GET /{pid}/export` were the only handlers running a
record-level ABAC decision (`crate::auth::authorize_record`); `list`,
`search`, and `check_duplicates` returned every active pathway's
pid/name (or scored-hit) unconditionally. With `CARE_PATHWAY_REQUIRE_AUTH`
on and a policy that **denies** read on some pathways (e.g. a
`resource.sensitive_setting`-gated rule — the exact scenario `GET /{pid}`'s
own docs describe), those three collection endpoints still surfaced a
denied pathway's existence and name — a collection read disclosing more
than the equivalent single read (`agents/share/security.md` invariant
5). A new `readable_refs` helper filters `list`/`search` rows through
`authorize_record` per record, omitting a denied one rather than
erroring the whole call; `check_duplicates` gained a `MaybeAuthUser`
extractor (it took none before) and applies the identical per-candidate
filter before scoring a hit. With enforcement off (the default) or no
deny rule configured, this is a no-op. New DB-gated test
(`tests/list_search_check_duplicates_authz.rs`) proves a denied
caller's `list`/`search`/`check-duplicates` all omit a sensitive
pathway while still surfacing an ordinary one, and that an unrestricted
caller sees both everywhere. See spec/index.md CP-T2 (including a
correction to the task's original "mask the provider fields" framing —
`PathwayRef`/`ScoredRef` never carried `provider_name`/`provider_id` to
begin with, so the real, provable gap was authorization filtering, not
field redaction).

### Changed — FHIR `PlanDefinition` search now resolves through Tantivy (CP-T4)

`GET /fhir/PlanDefinition?<params>` scanned up to `FHIR_SEARCH_SCAN_CAP`
(1000) rows from Postgres via `PathwayModel::list` on every request, even
though this crate indexes via Tantivy for the native
`/api/care-pathways/search` endpoint. A query naming `name` or
`identifier` (the resource's only text-bearing FHIR search params) now
resolves candidates through `crate::search::engine()` +
`PathwayModel::find_by_pids`, the same retrieval the native search
handler uses; a query with neither still falls back to the original
capped scan. `FhirPlanSearchParams::matches` is unchanged and remains
the authoritative, field-precise filter in both branches. `parse_pids`
in `controllers/care_pathways.rs` is now `pub(crate)` for reuse. New
DB-gated tests (`tests/requests/fhir.rs`): an ordering-independence
proof that a `name=` search finds an oldest-created target ahead of
newer distractors, and a pin that bare-`_id` search still falls back to
the scan. Twin of organization-service's ORG-T5. See spec/index.md
CP-T4.

### Security — `same_as` URL well-formedness validation (CP-T3)

`src/validation.rs`'s `same_as` field was only length/cardinality-capped,
never checked to parse as a URL. Since `same_as` also drives the
matcher's R-2 deterministic short-circuit (case-folded string overlap),
a garbage non-URL value stored on two different pathways could still
deterministically match them. Added `is_valid_url` (the same lightweight
`http://`/`https://` scheme check every sibling entity crate applies)
and wired it into `problems()` as a per-entry check. New unit tests plus
a DB-gated request-level `422` pin (`tests/requests/care_pathways.rs`).
See spec/index.md CP-T3.

### Added

- Real OpenTelemetry OTLP export (`src/observability.rs`, repo
  `tasks.md` PRO-H12 slice 5 of 7): a `tracing-opentelemetry` bridge
  over an OTLP/gRPC span exporter, plus an OTLP/gRPC metric exporter
  feeding an `http.server.request.duration` histogram. On by default
  at `OTLP_ENDPOINT` (default `http://localhost:4317`); set it to the
  empty string to disable export and keep only local logging. Ported
  from organization-service's slice 4; confirmed rather than assumed
  that this crate, like organization's, has exactly one
  router-construction surface, so `trace_mw` is layered once in
  `after_routes`. Proved end to end against a real in-process OTLP/gRPC
  collector (`tests/otlp_export.rs`, `tests/otlp_middleware.rs`), not
  merely against in-process SDK state.

## [0.2.0] - 2026-08-27

### Added — stitched journeys, and a denial that no longer discloses

Two fixes to the cross-service journey work.

**`GET /api/instances/{pid}/journey`** follows a `continues_as` chain
across services and reports the whole journey. Its three design
questions, answered rather than deferred:

- **This service fetches, server-side.** The aggregator was the obvious
  alternative and is the wrong one: it is a link graph serving
  neighbours, and giving it a timeline read-model would duplicate every
  owning service's data to answer a question those services can already
  answer. Making the browser fetch each leg would need a credential per
  service, which is what the BFF pattern exists to avoid.
- **Under the caller's credential**, forwarded verbatim. A service
  identity would make this a **confused deputy**: a caller entitled to
  the pathway journey but not the inpatient stay would receive the
  stay's timeline anyway, because the far service would see only a
  trusted peer asking. No bearer presented ⇒ none forwarded, so the
  default-off posture is preserved rather than silently escalated.
- **A partial answer publishes no total.** Every leg carries a status
  and each resolved leg reports its own figures, but the combined
  figures are `null` with a stated reason unless *every* leg resolved.
  A stitched lead time missing a leg is not imprecise — it is wrong,
  understated by exactly the part nobody could see.

The stitched span runs earliest-start to latest-stop, **not** the sum of
the legs: the gap *between* two episodes is real waiting and is usually
the finding. A local leg (a transfer to another pathway) needs no HTTP
and no configuration, so the commonest journey stitches out of the box.
The peer contract is four numbers — clock bounds, lead time, value time
— so participating does not couple a service to another's domain model.

Safety: only operator-written URL templates are contacted (nothing is
derived from a record), the client does not follow redirects so a peer
cannot steer it at an internal address (SEC-B11), requests are
timeout-bounded, and the walk is depth- and cycle-bounded — the write
path refuses a self-link, but a longer ring is invisible from either end
at write time, so the read terminates on its own.

**A denied link request is now `404`, not `403`.** A `403` answers the
question the caller was not allowed to ask: "this journey exists and you
may not see it" is itself a disclosure, and on a mental-health or
palliative pathway it is *the* disclosure. An empty list and a denied
read are now indistinguishable, and the traversal collapses a peer's
`403` and `404` into one leg status so the leak cannot reopen from the
far side. A `401` is deliberately left alone — "you sent no credential"
discloses nothing, and folding it into `404` would leave an
unauthenticated client retrying forever.

The cost is real and worth stating: a misconfigured operator sees `404`
where the truthful answer is "your policy denies this". The audit trail
carries the denial, so the information is moved somewhere the caller
cannot read rather than lost. The trade is **not** made on the pathway
record endpoints, which still return `403`: a template is a document,
not a person, and knowing one exists discloses nothing about anybody.

`reqwest` is registered in the SOUP register with its SSRF rationale.

### Added — cross-service journey links (`continues_as`)

This service now originates cross-service edges. The v1 kind is
`continues_as` — one subject's journey passing from a care-pathway
**instance** into the next episode: another pathway (a transfer), an
inpatient stay, or a case.

**It closed three blockers that had been recorded as one deferral.**

1. **The edge kind existed nowhere.** The shared `entity-ref` registry
   gained `continues_as` and two entity types: `care_pathway_instance`
   and `patient_flow_stay`. The first matters because a journey belongs
   to an *enrolment*, not to the template — linking templates would
   assert that two documents continue into one another, which means
   nothing. The second is the first type owned by a **consumer
   application** rather than an index registry, which is deliberate and
   narrow: a journey does not stop at the registry boundary, so its far
   end has to be nameable. All eight existing dependents still compile —
   the change is additive, and the registry's exhaustive `match` arms
   are what forced each new variant to be given a sensitivity and an
   endpoint rule rather than defaulting into the lighter tier.
2. **This service originated no edges.** It now has the `entity_links`
   write-side — migration, model, `POST`/`GET`/`DELETE
   /api/instances/{pid}/links`, and the aggregator's reconciliation pull
   `GET /api/instances/links[?since=]` — following the case service's
   reference implementation. The `Envelope` gained the `Linked` /
   `Unlinked` kinds and an **additive** `data` field
   (`skip_serializing_if`, so existing CRUD envelopes stay
   byte-identical and nothing downstream has to change), emitted through
   the transactional seam so an edge and its event share one commit
   boundary.
3. **The governance was unwritten.** It is now
   [cross-service-linking.md §10.2](../../agents/share/cross-service-linking.md).

`continues_as` is **high** sensitivity, alongside `subject_of`:
"this patient's stroke pathway continued as that inpatient stay" is
clinical data about a named person. So edges are authorised at the
**read-the-journey** level — against the instance's own pathway template
attributes, including the `sensitive_setting` flag covering
mental-health and palliative pathways, so a sensitive journey's edges
are exactly as hard to touch as the journey. Every write is audited. The
bulk pull is gated as a privileged read, because surfacing every journey
edge at once maps which patients moved between which services, which is
a materially different disclosure from reading one.

Two smaller refusals: a journey cannot continue as itself (a one-node
cycle would make a stitched timeline non-terminating), and re-asserting
an edge is idempotent on `(from_pid, kind, to_ref, valid_from)` with
`NULLS NOT DISTINCT`, so a retried write revives rather than duplicates
and the aggregator's dedup on `edge_id` keeps working.

The new dependency is registered in the IEC 62304 SOUP register — the
build refused to proceed until it was, which is the compliance
machinery working rather than a formality.

**Known gap, named rather than implied:** a denied read of an edge is a
`403`, distinguishable from an empty list, which leaks the edge's
existence to a caller who may not read it. Closing it means `404` on a
denied read.

### Added — time-based-analysis flow gauges (TBA-11)

A default-off Prometheus gauge family, `care_pathway_flow_*`: cohort
value-adding ratio, p90 lead time, coverage and instance count per
pathway, refreshed by a background loop
(`CARE_PATHWAY_FLOW_METRICS_SECS`, unset ⇒ the loop never starts and
the family never appears).

**Periodic refresh, not scrape-time computation.** Computing on scrape
would put a cohort analysis over the whole registry on the scrape path
— a 15-second scrape interval quietly becoming a 15-second full-estate
query, on an endpoint that needs no token. Updating on write cannot
work at all: these are derived figures, and a journey's ratio changes
when time passes and nothing is recorded, which is exactly the case
with no write to hang an update on.

**Two bounds, because `/metrics.prom` is on the public allow-list.** It
stays scrapeable with `CARE_PATHWAY_REQUIRE_AUTH` on, so anything
exported there is readable by whoever can reach the port.

1. **Small cohorts are suppressed**, on the same reasoning as the API's
   own suppression (spec §12.2). A p90 lead time over three patients
   *is* a patient's lead time; withholding it from the API while the
   exporter published it would be a side door.
2. **Per-pathway series are capped** (default 50, largest cohort
   first). One series per record is how a Prometheus install falls
   over, and a metric that takes the monitoring down is worse than no
   metric.

Neither bound is silent — `..._suppressed` and `..._dropped` ship
beside the rows, and `..._last_refresh_timestamp_seconds` is what a
scraper alerts on to tell a healthy zero from a refresh loop that died.

Three smaller decisions: the label is the pathway **pid**, never its
name, because a rename would fork the series and silently reset its
history; every labelled series is **reset** before each pass, so a
pathway that drops out loses its series rather than keeping a stale
value that looks live; and a `None` figure is left **absent** rather
than written as zero, because an undefined ratio is not a ratio of
nothing.

The env parsers are pure functions over `Option<&str>` rather than
env readers — this crate forbids `unsafe`, so a unit test cannot set a
process variable, and the pure shape made the whole matrix testable
instead of untested.

### Added — time-based analysis (TBA-1 … TBA-7)

The time dimension of the pathway. Everything the instance layer
recorded before was either a point in time (`instance_events`) or a date
with no start (`instance_steps`), so the one question time-based
analysis exists to answer — *of the calendar time this patient spent on
the pathway, how much of it was care?* — could not be asked at all.

The method (Dr. R. C. Barker's time-based analysis, whose published NHS
journeys measure **8–14%** value-adding time) is unified here with
**value stream mapping** for the classification and metric names, and
**queueing theory** for the flow mathematics. Full contract:
[`spec/time-based-analysis.md`](../spec/time-based-analysis.md).

- **`instance_segments`** — the new primitive: a bounded interval on one
  instance, classified `value_adding` / `necessary_non_value_adding` /
  `unnecessary_non_value_adding`, with a stage, an optional VSM waste
  type, an actor and a location. A partial unique index enforces
  at-most-one-open-segment in the database, so a concurrent double-POST
  cannot open two.
- **An explicit pathway clock** — `clock_start_at` / `clock_stop_at` on
  `pathway_instances`, set at enrolment and at close, and **backfilled**
  from `enrolled_on` / `closed_on` so instances predating the migration
  are analysable at day resolution the moment it runs. Every response
  declares which source each end came from, so a day-resolution figure
  is never mistaken for a measured one.
- **`src/tba.rs`** — the pure analysis: interval union and subtraction,
  clipping, the four-bucket clock partition, gaps, handoffs, nearest-rank
  percentiles, the NHS access-standard catalogue, cohort aggregation,
  constraint ranking, and Little's Law. No I/O and no clock read
  (`as_of` is a parameter), so all 30 of its tests run without a
  database.
- **Endpoints** — `POST`/`GET /api/instances/{pid}/segments`,
  `POST …/segments/{seg}/close`, `POST …/clock`, plus the read-only
  `…/time-analysis`, `…/timeline`,
  `/api/care-pathways/{pathway}/time-analysis`, `…/constraints`,
  `/api/instances/flow` and `/api/instances/time-standards`. Documented
  in `openapi.json`, behind the same blanket guard, and audited.

Three decisions are load-bearing and are pinned by tests rather than
left to comments:

1. **The denominator is elapsed calendar time**, never the sum of
   recorded activity. Under the alternative, a service recording only
   its value-adding work would score 100% — recording *less* would score
   *better*, which is the exact inversion the method exists to expose.
   Unrecorded time counts as non-value-adding, and `coverage_ratio` +
   `confidence` disclose how much of the figure rests on that
   assumption, so an unmapped journey reads as *"we do not know"* rather
   than *"catastrophically inefficient"*.
2. **Overlapping segments are unioned, not summed.** Two clinicians for
   the same hour is one hour of wall-clock and two of effort; summing
   would push the ratio above 1. The union feeds the ratios, the raw sum
   is reported separately as touch time (φ).
3. **There is no clock pause.** Waiting-time measurement is the most
   gamed metric class in health systems, and the mechanisms are known:
   pause the clock, stop it on a milestone that is not treatment,
   exclude a category. Instead the clock runs start to stop, a
   patient-caused delay is a *segment* that stays visible and
   subtractable by the reader, and every millisecond lands in exactly
   one of four buckets that sum to the lead time by construction — a
   property test, not a promise.

Cohorts below five instances withhold percentile detail, which would
otherwise identify an individual journey by arithmetic. The output is
never per-clinician: a method that turns frontline staff's own records
into their appraisal destroys the data quality it depends on.






### Added — cargo-fuzz harness for the request-path logic (FUZZ-2)

A `fuzz/` [`cargo-fuzz`](https://rust-fuzz.github.io/book/) crate with
three coverage-guided libFuzzer targets. Until now the harnesses covered
only the dependency-light libraries; the services had none, despite
carrying the surface that actually faces the network.

- **`validate_json`** — the real request path: arbitrary bytes →
  `serde_json` → `CarePathway` → `validation::problems`. Never-panic,
  deterministic, and a **bounded problem report**.
- **`validate_built`** — the validator driven directly, building the
  `CarePathway` from raw bytes so the fuzzer controls array cardinality and
  entry contents without first having to learn JSON. A run of NUL bytes
  becomes a run of blank entries — the exact SEC-M8 shape.
- **`merge_pathways`** — the merge fold over two arbitrary payloads:
  never-panic; the survivor keeps its `name`; deterministic; and
  **absorbing**, so a retried merge cannot inflate the record.

The sub-crate declares an empty `[workspace]` table: this crate is a
workspace root, so `fuzz/` would otherwise be pulled in as a member, and
a cargo-fuzz build needs its own sanitizer flags and lockfile. Nightly
only, so it is exempt from the repo MSRV. See
[`fuzz/README.md`](./fuzz/README.md).

### Fixed — an over-long array produced one `422` problem string per entry (SEC-M8)

`validation::problems` reported an over-long array's cardinality
violation once and then still walked **every** entry, so a payload with
ten thousand malformed `condition_codes` came back with ten thousand problem strings — which
the controller joins into a single `422` body. A small request bought a
large response. Worse here than a blank check: each entry also ran an
ICD-10 / ICD-11 / SNOMED CT code validation, SNOMED including a Verhoeff
check digit.

Every per-entry loop now walks a new `inspected()` helper, which yields
at most `MAX_ARRAY_LEN` entries. The cardinality problem already rejects
the payload, so inspecting the tail decides nothing; bounding the
**report** is the same input-bounding rule (SEC-M1) as bounding the work.
The helper is named rather than inlined at each call site so a per-entry
loop added later without it reads as different from the ones that have
it. Pinned by a test.

Case landed this first as the reference; this is the roll-out
(repo `tasks.md` SEC-M8b).

Measured with `benches/service_bench.rs`: the oversized-array rejection
path went from **112 µs to 4.9 µs**, a ~96% reduction.

### Fixed — the search index built a new Tantivy writer on every write

`SearchEngine::index_pathway` (and `delete_*` / `clear`) called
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
  check actually calls, against a populated index). The validation group additionally prices `condition_code_issue` on its own, since it is the one rule whose cost grows with how thoroughly a pathway is coded. The SOUP register gained the `criterion` annotation — the crate's own IEC 62304 §8.1.2 gate caught the unannotated dependency, as designed.
- `criterion` is a new dev-dependency; test-only, so it is not in any
  release artefact.

### Added — declared MSRV (Rust 1.95)

- `Cargo.toml` now declares `rust-version = "1.95"`, the repository's
  **current stable minus three** floor
  (`spec/rust-msrv-n-minus-3/index.md`). Sourced from `ci/msrv.txt` and
  enforced by `scripts/ci-check.sh msrv`, which asserts the declared
  value matches that file and then compiles the crate — `--all-targets`,
  so benches and tests count — against the 1.95 toolchain. Behaviour is
  unchanged; what changes is that the floor is now a checked claim
  rather than an unstated assumption.

## [0.1.0] - 2026-08-04
### Added — Durable event bus: real Fluvio broker sink (BUS-3, 2026-08-03)

Ported from case-service's BUS-1 reference implementation
(`case/case-service-with-axum/src/relay.rs`), mechanically adapted to
this crate's `CARE_PATHWAY_` env prefix and `care_pathway` entity token.
All three phases of the durable event bus are now done: transactional
outbox (Phase 2), relay/retention (Phase 3, already landed), and now the
real-broker sink.

- `src/relay.rs` — `FluvioSink` (`impl EventSink`), behind this crate's
  own `fluvio` Cargo feature (off by default, so a default build's
  dependency tree and behaviour are unchanged). `spawn()` now selects
  `FluvioSink` over the existing `LoggingSink` when
  `CARE_PATHWAY_FLUVIO_ENDPOINT` is configured (default topic
  `mxi.care_pathway.events`, overridable via `CARE_PATHWAY_EVENT_TOPIC`).
  An endpoint configured **without** the `fluvio` feature compiled in is
  a clean refusal to start the relay (logged at `error`), never a
  silent `LoggingSink` fallback that would mark outbox rows published
  without ever reaching a real broker (the same "no fallback on an
  explicit backend choice" posture as the bulk artifact store, §12 of
  `agents/share/bulk-import-export.md`). The initial broker connection
  retries indefinitely rather than falling back.
- `Cargo.toml` — `fluvio = { version = "0.50", optional = true }` +
  `[features] fluvio = ["dep:fluvio"]`, alongside the crate's existing
  `s3` optional-feature pattern.
- `compose.fluvio.yaml` + `Dockerfile.fluvio-cli` — an opt-in local
  Fluvio broker (`mxi-care-pathway-fluvio-*` containers), for manual
  exercise of the `fluvio` feature; not part of any automated CI stage.
- `tests/fluvio_relay.rs` — a `fluvio`-feature-gated, `#[ignore]`d live
  round-trip test, verified today by compiling under `--features
  fluvio` (no broker is stood up by any automated run in this repo).
- `compliance/soup.tsv` — a `fluvio` SOUP row.

### Added — Privacy: field masking + GDPR export (2026-08-02)

Repo tasks.md P-2 (as P-1/organization). A `CarePathway` is a
**template** — it names no patient — so the masking scope here is
deliberately thinner than organization's: only `provider_name` /
`provider_id` are redacted; every clinical field (`name`,
`condition_codes`, `interventions`, `keywords`, `identifiers`) is left
alone, since masking it would defeat the registry for no privacy gain.

- `src/privacy.rs` — `mask_pathway` + `export_pathway`, mirroring
  organization's shape (masked-value tail-preserving redaction, an
  export envelope that declares whether it is partial).
- `src/auth.rs` — `authorize_record` + `care_pathway_resource_attrs`.
  The resource attributes are `care_setting` (a policy discriminator)
  and a new `sensitive_setting` flag: `true` for `mental_health` /
  `palliative` pathways, the two settings that carry special-category
  treatment under UK Common Law Duty of Confidentiality and analogous
  regimes even though the template names no one.
- `GET /api/care-pathways/{pid}` now honours the ABAC `mask`
  obligation, returning the redacted view instead of the full record.
  New `GET /{pid}/masked` (always-redacted view) and `GET /{pid}/export`
  (audited GDPR right-of-access) endpoints.
- The export is audited as a **disclosure** via the existing
  `disclosure::action::EXPORT` (this crate's own HIPAA §164.528
  machinery, richer than organization's plain `AuditModel::record`) —
  every export, masked or not, is a recordable compliance event.
- **Explicitly out of scope, not silently skipped**: the
  patient-identifying fact is a specific person's *enrolment* on a
  pathway — `pathway_instances.subject_ref`, a `person:<uuid>`
  reference — which lives on the instance layer, not on `CarePathway`
  at all. Masking/authorizing that linkage (the clinical analogue of
  the `case ↔ person` `subject_of` edge) is tracked in spec §16 as a
  follow-up.
- DB-gated: `tests/masking.rs` (new, 2 tests — the obligation
  end-to-end, and a record-level-decision proof that a
  non-sensitive-setting read is *not* masked by the same
  `dept=partner` policy) + 2 new tests in
  `tests/requests/care_pathways.rs` (`masked_view_and_export_are_served`,
  `masked_view_and_export_are_404_for_unknown_pid`) + 2 new DB-free
  unit tests in `src/auth.rs`.
- No SOUP register change (no new dependency).
- Fixed stale spec/AGENTS prose left over from S-2 (2026-08-01): both
  still described the name search as Postgres `ILIKE` in a couple of
  places despite Tantivy having landed.

### Changed — loco-rs 1.0.1 (2026-08-02)

- **loco-rs 0.16 → 1.0.1**: sea-orm 1.1 → 2.0, sea-orm-migration → 2.0,
  sea-query → 1.0. Raw `Statement` queries in `models/audit_logs.rs`
  (the advisory-lock statement) and `tests/requests/compliance.rs` move
  to `execute_raw`; a `useless_conversion` in `models/event_outbox.rs`
  from a now-redundant `.into()`.
- **loco's `ColType::PkAuto` now generates a 64-bit primary key.** The
  `care_pathways`, `audit_logs`, and `merge_records` entities move from
  `i32` to `i64`, along with every place that carries one of their row
  ids: the audit hash-chain (`ChainBreak.id`, the checkpoint's
  `anchor_id`), and the compliance test fixtures. The five
  `instances`/`outcomes` tables and `event_outbox` stay `i32` — their
  migrations write raw SQL (`id SERIAL PRIMARY KEY`) rather than the
  loco schema DSL, so they never picked up the width change.
- **sea-orm 2.0 dropped `DatabaseConnection::Disconnected`**, the
  variant `src/compliance/disclosure.rs`'s test used as a stand-in for
  "a connection that errors if touched" (proving the read-audit no-op
  path never reaches the database when auditing is off). Replaced with
  a `MockDatabase` carrying no queued results, which errors identically
  on the first real query — added as a `mock`-feature dev-dependency so
  it never reaches a release build.
- No behavioural change; verified with the full DB-gated suite (46
  tests, unchanged from before this bump) against a freshly migrated
  Postgres 18. The IEC 62304 SOUP gate needed no new entry — `loco-rs`
  and `sea-orm` were already registered in `compliance/soup.tsv`; this
  is a version bump of existing dependencies, not a new one.

### Added — Tantivy full-text search, fuzzy + phonetic, dedup blocking (2026-08-01)

Replaces the Postgres `ILIKE` name search (spec §13 T-6), following
organization's loco-adapted pattern.

- **`src/search/`** — the index schema and a `SearchEngine` facade.
  Indexed: `name`, `alternate_names`, Soundex codes of every name token,
  `provider_name`, identifier values, `keywords`, **`condition_codes`**
  (as lowercased `system:code` pairs) and `interventions` full-text;
  `pathway_code`, `provider_id`, `care_setting` and `active` exact. Only
  `pid` is stored — hits resolve against Postgres, which stays the source
  of truth.
- **What that buys clinically:** a pathway's *defining* attribute is the
  condition it targets, and an `ILIKE` over `name` could not find it. A
  search for `I63` or `thrombolysis` or `NICE-NG128` now reaches the
  right pathway; pinned by a DB-gated test.
- **`GET /search`** keeps `?q=` and its pagination, and gains
  `fuzzy=true` (Levenshtein ≤ 2) and `phonetic=true` (Soundex). Its
  `X-Total-Count` now comes from the index's `Count` collector rather
  than a SQL `COUNT(*)`.
- **`check-duplicates` blocks on the index** (fuzzy title + exact
  identifier + phonetic routes, ≤ 200 candidates) instead of scanning up
  to 1000 rows, so a duplicate's reachability depends on similarity
  rather than insertion order. An unavailable index is a `503`, never a
  silent "no duplicates" — that answer would let a caller create a
  duplicate believing it had been checked.
- **Indexing is wired into `src/streaming.rs`**, the seam both the native
  and FHIR controllers write through, after the write is durable and
  best-effort: a failed index write is logged at `ERROR` and never fails
  a committed request.
- **Recovery:** `cargo loco task search_reindex` rebuilds from the
  database, and an empty index over a populated table is rebuilt at boot
  (`CARE_PATHWAY_SEARCH_BOOT_REINDEX=0` opts out).
- New environment variables: `CARE_PATHWAY_SEARCH_INDEX_PATH`,
  `CARE_PATHWAY_SEARCH_BOOT_REINDEX`.
- `tantivy` is annotated in `compliance/soup.tsv` — the SOUP gate failed
  the build until it was, which is the IEC 62304 §5.3.3 machinery doing
  its job rather than an obstacle.

### Added — pagination on list and search (2026-08-01)

Follows the family convention fixed in `agents/share/restful.md` and
first implemented in organization.

- **`GET /api/care-pathways` and `GET /api/care-pathways/search` take `?limit=` and `?offset=`**
  and report `X-Total-Count` / `X-Limit` / `X-Offset`. The body stays a
  bare array, so no existing caller changes.
- Defaults reproduce the old hard caps (100 / 50), `limit`
  clamps to 500 rather than erroring, and an `offset` past 10 000 is a
  `400` (an unbounded offset makes the database materialise and discard
  arbitrarily many rows — SEC-G7).
- The search total is a `COUNT(*)` over the same predicate rather than
  the page length: a page cannot tell a caller how much there is, which
  is the point of the header.
- Pinned by a DB-gated request test walking a window, checking the total
  exceeds the page, the clamp, and the `400`.

### Added — key rotation and policy hot-reload without a restart (2026-08-01)

AU-2, the loco-style half of the rollout (case was the reference; the
five axum-style services landed the same day as AU-1).

- **The verifier and the ABAC policy are now reloadable holders**
  (`ReloadableVerifier` / `ReloadablePolicy`) that the blanket guard
  **and** the bearer extractors read per request. They were boot-only
  `OnceLock` snapshots, so a rotated key set or an edited policy could
  not have reached a running process at all.
- **`spawn_key_refresh`** re-fetches `CARE_PATHWAY_PASETO_KEYS_URL` every
  `CARE_PATHWAY_PASETO_KEYS_REFRESH_SECS` (default 3600; `0` disables; a no-op
  when the URL is unset). A failed fetch **keeps the current key set** —
  a transient auth-service outage must not lock every caller out.
- **`spawn_policy_watcher`** polls `CARE_PATHWAY_ABAC_POLICY_FILE`'s mtime every
  15 s and calls `reload_policy()`; a malformed edit falls back to the
  built-in default rather than leaving the service unprotected.
- The existing `tests/enforcement.rs` activation proof already covered
  the guard, so it needed no change — it now exercises the reloadable
  holders by construction.
- New environment variable: `CARE_PATHWAY_PASETO_KEYS_REFRESH_SECS`.


### Added — row-level record integrity (2026-07-25)

- Every `care_pathways` row now carries a `content_hash` — SHA-256 over
  its `pid`, `name`, payload, `active` flag and `deleted_at` —
  recomputed on **every** write (migration
  `m20260726_000008_record_integrity`). Set inside the model write
  helpers and the erasure path, so no caller can omit it.
  `GET /api/compliance/records/verify` recomputes and names any row
  changed outside the service.
- This closes the gap the audit chain deliberately left: the chain
  attests to the **trail**, this attests to the **records**. Neither
  subsumes the other, and the remaining gap — a row deleted outright in
  SQL — is covered by the chain, because a legitimate delete writes to
  it.
- `created_at` / `updated_at` are excluded from the digest on purpose:
  they are ORM- and database-set, so binding them would produce false
  mismatches. Stated in spec §12.1 rather than left implicit.

### Changed — audit-write failure is now a deployment choice (2026-07-25)

- `CARE_PATHWAY_AUDIT_FAIL_CLOSED` (**default off**) decides what
  happens when a read-audit write fails: off logs and serves the read
  (previous behaviour); on refuses it with `503` on both the native and
  FHIR surfaces, disclosing nothing the service cannot account for.
- `record_access` returns `Result<(), AuditWriteRefused>`, so the choice
  is explicit at every call site instead of swallowed in the helper.
  Mutation audits were already fail-closed under the `outbox` transport.

### Added — regulatory compliance controls (2026-07-25)

The family's **reference implementation** of the four control-driving
frameworks in `agents/share/compliance-for-healthcare.md` §2 (spec §12,
entity spec §12.4). Migration `m20260725_000007_compliance` adds
`prev_hash` / `hash` / `context` / `disclosure` / `redacted_at` to
`audit_logs`, all nullable or defaulted, so existing rows stay valid.

- **HIPAA — tamper-evident audit history.** A SHA-256 hash chain over
  `audit_logs`: each row binds its own content and its predecessor's
  hash, so an insert, delete, reorder, or edit breaks verification
  (§164.312(c)). `GET /api/compliance/audit/verify` reports the counts,
  every break with its row id and kind, and the chain head. Appends are
  serialised with `pg_advisory_xact_lock`; under
  `CARE_PATHWAY_EVENT_TRANSPORT=memory` a concurrent-append fork is
  possible and is reported (and documented) rather than hidden.
- **HIPAA — read and disclosure auditing.** `CARE_PATHWAY_AUDIT_READS`
  (**default off**) audits reads, searches, exports, and FHIR reads,
  recording the caller's declared `X-Purpose-Of-Use` /
  `X-Disclosure-Recipient` / `X-Destination-Region` alongside the
  deployment's standing declarations.
  `GET /api/care-pathways/{pid}/audit/disclosures` is the §164.528
  accounting, and states whether it is complete or incomplete.
- **GDPR Art. 17 erasure that survives the chain.**
  `POST /api/care-pathways/{pid}/erase` tombstones the payload, redacts
  audit content, and appends a chained `erased` row — the chain still
  verifies, and the record that *something happened, when, and by whom*
  survives. Irreversible, idempotent, and **destructive** under ABAC.
- **GDPR / EHDS declarations.** Data residency, lawful basis, Art. 9(2)
  condition, and transfer safeguard default to `undeclared`, are
  reported at `GET /api/compliance`, and are stamped into every audit
  row. A cross-region export is recorded as a Ch. V transfer.
- **ONC / HTI conformance machinery.** A declared `meta.profile` on
  every rendered resource, must-support / cardinality validation, and
  **terminology validation against bound value sets** (ICD-10 / ICD-11 /
  SNOMED CT); `POST /fhir/PlanDefinition/$validate`; SMART discovery at
  `/fhir/.well-known/smart-configuration` (served only when a real
  authorization server is configured); an extended
  `CapabilityStatement`; and FHIR Bulk Data `$export` → status →
  NDJSON → cancel.
- **IEC 62304 / SaMD evidence.** `compliance/lifecycle.md` (safety
  classification + clause→artefact index), `compliance/soup.tsv` (the
  §8.1.2 SOUP register), a CycloneDX SBOM derived at compile time from
  the crate's own `Cargo.lock` (`GET /api/compliance/sbom`,
  `cargo run --bin sbom`), a machine-checked requirement→test
  traceability matrix (`compliance/traceability.tsv` +
  `tests/traceability.rs`), and `scripts/sbom.sh` /
  `scripts/build-reproducible.sh`.
- **`GET /api/compliance`** reports software identification, build
  provenance, the live control state, the data-protection declarations,
  and, per framework, what is **not** claimed — asserted by tests, so
  the report cannot quietly become marketing.

**Not claimed:** ONC certification (this serves FHIR R5; certification
targets R4 + US Core, and `PlanDefinition` has no US Core profile),
SMART App Launch itself (the credential is PASETO, not OAuth 2.0),
medical-device qualification, or an ISO 14971 risk file. See spec
§12.5.

### Changed (2026-07-25)

- `/fhir/metadata` and `/fhir/.well-known/smart-configuration` are now
  on the blanket-guard **public** allow-list: FHIR and SMART discovery
  must be reachable before a client holds a credential, and neither
  document exposes pathway data.
- `POST …/erase` joins `merge` / `deduplicate` / `import` in
  `auth::DESTRUCTIVE_POST_SUFFIXES`, so an `access=write` caller cannot
  reach an irreversible operation.
- FHIR create/update now validate against the declared profile and its
  terminology bindings in addition to the payload rules, so a code that
  is well-formed JSON but invalid in a bound system is a `422`.
- `validation::condition_code_issue` is a new public, index-free form of
  the existing per-code check, so the FHIR layer can report against a
  FHIR element path.

### Added — instance outcomes (2026-07-20)

- Recorded closure `outcome` on instances + an `instance_measures`
  table (clinical / PROM measures over time); a record-measure
  endpoint; and `GET /api/care-pathways/{pid}/outcomes` — the
  closed-instance outcome distribution + per-measure latest-value
  averages, derived only from what was recorded (migration
  `m20260720_000006_outcomes`).

### Added — instance layer (2026-07-20)

- An operational layer over the pathway registry: patients enrolled on
  a pathway template (`pathway_instances` + steps + care team +
  events; migration `m20260720_000005_instances`), with an
  active↔on_hold→terminal lifecycle, a review cadence, urgency
  escalation, step completion, and care-team assignments. Derived
  views: caseload by setting/urgency, the overdue-review register,
  care-team load, and the per-pathway chronic cohort. Instance state
  is never part of the matcher payload.

### Added — registry insight views (2026-07-20)

- Five read-only derived views (`controllers/insights.rs`): setting +
  `specialty:<x>` directory, condition-coverage gaps, cross-provider
  variants (with the `jurisdiction:<x>` facet), provider directory,
  and language coverage. No migration, no matcher change — facets from
  existing DTO fields + two disclosed keyword conventions.

### Fixed

- 2026-07-18 — **Order-dependent enforcement test** (QA-CP-FLAKE):
  `require_auth_gates_api_but_not_openapi` set
  `CARE_PATHWAY_REQUIRE_AUTH` inside the shared requests binary, but
  the flag's `OnceLock` was cached by whichever sibling test booted
  first — it only passed when it happened to run first. Moved to its
  own `tests/enforcement.rs` binary (the case / patient-flow
  pattern). Full DB-gated suite green vs Postgres 18.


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

- **SEC-G6: trailing slash can no longer downgrade a destructive POST.**
  `derive_action` classified `/merge` / `/deduplicate` / `/import` via
  `path.ends_with`, so a trailing slash (`POST …/merge/`) fell through to
  `Write` — a non-admin `access=write` caller could reach a destructive op.
  The path is now `trim_end_matches('/')`-normalised first. Test extended.

- **SEC-B6: relay claims outbox rows with `FOR UPDATE SKIP LOCKED`.** The
  Phase-3 relay drained via a plain unlocked `SELECT … WHERE published_at IS
  NULL`, so with more than one instance every relay would **double-ship** the
  same rows. `drain_once` now runs in a transaction and `unpublished` claims
  rows with `FOR UPDATE SKIP LOCKED` (a second relay skips locked rows; the
  lock releases on commit). Delivery stays at-least-once (consumers dedupe on
  `event_id`).

### Security — input-size caps on payload validation (SEC-M1) (2026-07-13)

- `src/validation.rs` now rejects oversized `CarePathway` payloads before
  they are stored or matched. The matcher runs O(n·m) Jaro-Winkler and
  Jaccard over the payload's text fields and arrays, so an unbounded
  string or array is a CPU/memory DoS — amplified by the
  `check-duplicates` scan over every stored record. New named caps
  enforced in the `problems` entrypoint (collecting *all* over-cap
  problems, surfaced as one `422`): `MAX_TEXT_LEN = 1024` per single
  free-text field (`name`, `pathway_code`, `provider_id`,
  `provider_name`; counted in Unicode scalar values), `MAX_ARRAY_LEN =
  256` per array (`alternate_names`, `condition_codes`, `interventions`,
  `keywords`, `identifiers`, `same_as`, `in_language`), and
  `MAX_ITEM_LEN = 512` per string entry inside an array (including
  `condition_codes[i].code` and `identifiers[i].value`). Messages such as
  `"name: exceeds 1024 characters"`, `"keywords: exceeds 256 entries"`,
  `"keywords[3]: exceeds 512 characters"`. All existing format checks are
  unchanged. New DB-free unit tests cover an oversized field, array,
  and array entry (one problem each) plus a large-but-within-caps record
  (zero problems).

### Changed — event bus: audit now joins the outbox transaction (2026-07-08)

- Under the `outbox` transport, the `audit_logs` write now rides the
  **same transaction** as the entity mutation and its `event_outbox` row
  (`agents/share/event-bus.md` §3 — the three "can never disagree"). It
  was previously a best-effort side channel written *after* the
  transaction committed, so a crash or audit failure could leave a
  committed change + event with no audit row. `AuditModel::record` is now
  generic over `ConnectionTrait`; the `create/update/delete/merge_and_emit`
  functions own the audit write (strict/in-txn under `outbox`, best-effort
  logged under `memory`), and the controllers no longer audit separately.
  New DB-gated `tests/outbox_audit.rs` drives `create_and_emit` under
  `outbox` and asserts entity + event + audit all commit together.
  (The `merge_records` history row stays a best-effort side channel — it
  is merge metadata, not the §3 audit trail.)

### Added — event bus: transactional-outbox storage (Phase 2 start) (2026-07-06)

- New `event_outbox` table (migration `…_000004_event_outbox`) + SeaORM
  entity + `models::event_outbox` — the durable hand-off buffer for the
  event bus (`agents/share/event-bus.md` §3). This crate is the family
  reference for the Phase-2 storage layer. Pieces:
  - `OutboxInsert::from_envelope` — the **pure** envelope→row mapping
    (pid parse, kind token, full-envelope JSONB payload, `occurred_at`
    stamp), DB-free unit-tested.
  - `Model::enqueue` — generic over `ConnectionTrait`, so a request
    handler can pass its own `&DatabaseTransaction` and give the entity
    write and the event one commit boundary.
  - `Model::unpublished` / `Model::mark_published` — the relay worker's
    poll (oldest-unpublished, id order) + ack (`published_at`).
  - Dedup unique index on `event_id`; partial index over unpublished rows.
  - Remaining (roadmap): the tx-aware `OutboxPublisher` behind the
    `EventPublisher` seam + handlers on an explicit transaction, then the
    Fluvio relay worker (Phase 3).

### Added — authz: ABAC policy authorization inside the blanket guard (2026-07-05)

- ABAC authorization landed (supersedes the earlier per-crate
  roles/RBAC sketch; family contract:
  `agents/share/authorization-attributes.md`). When
  `CARE_PATHWAY_REQUIRE_AUTH` is on, a verified PASETO token is
  further checked by the shared policy engine in
  `authentication-verifier` 0.3: the request's action is derived from
  the HTTP method plus the crate's destructive named POSTs
  (`auth::DESTRUCTIVE_POST_SUFFIXES` — `/merge`, `/deduplicate`,
  `/import`), and the policy is evaluated over the token's new `attrs`
  claim, first-match-wins, defaulting to allow-read / deny-mutation.
- New env vars `CARE_PATHWAY_ABAC_POLICY` (inline JSON) and
  `CARE_PATHWAY_ABAC_POLICY_FILE` (path); unset or unparsable ⇒
  `tracing::warn!` + the built-in default policy (`svc=true` ⇒
  everything; `access=admin` ⇒ destructive+write; `access=write` ⇒
  write) — the service always boots.
- `auth::enforce` now takes the HTTP method and the policy and returns
  `403` (deciding-rule reason) for a valid token the policy denies;
  `401` remains missing/bad credential. DB-free unit tests pin the
  family §7 matrix. Flag off ⇒ behaviour-neutral.

### Added

- **Boot-time PASETO key-set fetch over HTTP.** New env var
  `CARE_PATHWAY_PASETO_KEYS_URL`: when set, the service fetches the
  auth-service's published Ed25519 key set once at boot
  (`Verifier::from_paseto_keys_url`, `authentication-verifier` `fetch`
  feature) from `App::after_routes` via the new `auth::init_from_env`,
  seeding the process-wide verifier before serving. The fetched key set
  wins over `CARE_PATHWAY_PASETO_KEYS` (`tracing::info!`); any fetch
  failure logs a warning and falls back to the env key set, so the
  service always boots. Unset/blank URL keeps the prior env-injection
  behaviour exactly. Fetch-once only — a periodic refresh loop on key
  rotation is tracked as a future spec item (spec §16). Tests: a local
  ephemeral-port HTTP listener serving the test key set (the fetch-built
  verifier accepts a token signed by that key), a fast-failing-URL
  fallback pin (no panic), and a no-URL env-path pin. (Spec §9 auth
  section + §13 fetch follow-up.)

### Fixed

- **`cargo fmt` drift.** Reformatted `src/auth.rs` and
  `src/validation.rs` so `cargo fmt --check` passes again (no
  behavioural change).

### Changed

- **Auth pivot — sessions + PASETO (spec-level; code follow-up pending).**
  The family is moving off RS256 JWT + JWKS access tokens to server-side
  cookie sessions plus short-lived **PASETO v4.public** tokens verified
  offline against the authentication-service's published **Ed25519** key;
  the `authentication-verifier` becomes a PASETO verifier and RS256/JWKS
  is decommissioned. Front-ends adopt a BFF + httpOnly cookie + CSRF (the
  browser holds no token). The `CARE_PATHWAY_REQUIRE_AUTH` flag and
  blanket-enforcement semantics are unchanged — only the verified
  credential changes. Human-facing docs (README/agents/index) updated to
  describe the new model; runtime code follow-up is tracked in spec §13.
  Source of truth:
  [agents/share/authentication-sessions.md](../../agents/share/authentication-sessions.md).

### Documentation

- **Merge request-body field-name harmonization + worked examples.**
  Fixed the `README.md` Quick-start merge `curl` (was the unrecognized
  `survivor_pid`; now `main_pid`/`duplicate_pid`, matching the controller
  `MergeRequest` and the OpenAPI schema) and the `index.md` worked-flow
  merge row (was `{survivor_pid, dup_pid}`; now `{main_pid,
  duplicate_pid}`). Added a `README.md` multi-problem `422` example and
  an `Authorization: Bearer` / `whoami` example, and an `index.md`
  auth + `CARE_PATHWAY_REQUIRE_AUTH` note plus a cross-reference to the
  un-gated multi-dimension aggregation test. Reworded spec §15 so the
  roadmap reflects that all of the v0.1–v0.3 scope shipped together in
  the still-unreleased `0.1.0` line (the milestone split was never
  tagged).

### Tested

- **Self-merge `422` guard pinned DB-free.** Extracted the merge
  handler's equal-pid check into a pure `is_self_merge(main, dup)`
  predicate and added an un-gated unit test, so the §6.8 self-merge
  rejection holds on the default `cargo test` (previously covered only by
  the `#[ignore]`-gated `merge_with_equal_pids_is_422` request test).
- **Unknown-pid `404` on update + delete.** Added `#[ignore]`-gated
  request tests `update_unknown_pid_returns_404` and
  `delete_unknown_pid_returns_404`, closing the gap where only GET (and
  merge) had a `404` request test.
- **CI now runs the DB-backed request suite.** The `test` job gained a
  dedicated `cargo test --all-features --all -- --ignored` step against
  the already-provisioned Postgres service (the prior single step never
  passed `--ignored`, so every request-level test was silently skipped).
  Also removed a duplicate `- main` push branch in the workflow.

- **Doc harmonization pass (spec is the source of truth).** Refreshed
  the stale `README.md` Status section (now lists CRUD + `ILIKE` search +
  matching + merge + audit + in-memory streaming + OpenAPI/Swagger +
  Prometheus + offline JWT verification + blanket `/api/*` enforcement
  off-by-default as implemented, with only Tantivy full-text, durable
  event bus Phases 2–3, privacy, front-end merge action, and
  JWKS-over-HTTP fetch deferred) and the validation note (now covers
  ICD/SNOMED/UUID/DOI/BCP-47, all problems reported together). Corrected
  the `AGENTS.md` deferred list so blanket `/api/*` JWT enforcement is
  shown as implemented (off by default via `CARE_PATHWAY_REQUIRE_AUTH`)
  and only JWKS-over-HTTP fetch at boot remains deferred. Added a
  §6.12/§9 cross-reference for the `/metrics.prom` public path in the
  spec. Expanded `index.md`'s worked flow with merge / merges / audit /
  events / whoami / docs / metrics examples and a validation note.

### Tested

- **`validation::problems` multi-dimension aggregation pin.** Added a
  DB-free test asserting that a blank `name`, a malformed
  `condition_codes` entry, a malformed `identifiers` entry, and a
  malformed `in_language` tag each surface as a distinct problem in one
  call — pinning the §6.1 "all problems reported together" guarantee
  across every validated dimension at once.

### Added

- **Prometheus `/metrics.prom` endpoint.** A root-level
  `GET /metrics.prom` (Content-Type `text/plain; version=0.0.4`) for
  parity with the older Axum services. `src/metrics.rs` owns a
  process-wide `OnceLock<Metrics>` Prometheus `Registry` with four
  care-pathway counters (`care_pathway_created_total`,
  `_updated_total`, `_deleted_total`, `_merged_total`) plus an
  `http_requests_total` `IntCounterVec` (`method`, `path`, `status`);
  `Metrics::global()` and `Metrics::render()` (TextEncoder →
  text-exposition). The handler lives in `src/controllers/metrics.rs`
  and is mounted at the root via `App::routes` (mirroring
  `controllers/docs.rs`). The path is added to `auth::is_public_path`,
  so it stays open under blanket JWT enforcement (a scraper needs no
  token). The CRUD/merge controllers increment one counter per success
  path (create→created, update→updated, delete→deleted, merge→merged).
  New dependency `prometheus = "0.13"`. Un-gated tests: a DB-free
  `metrics` render test (every metric name + `# HELP`/`# TYPE` preamble +
  content type), an `auth::enforce` public-path test for `/metrics.prom`,
  and an `openapi` test for the documented `/metrics.prom` path.

- **Durable event bus — Phase 1 (in-memory envelope + `EventPublisher`
  seam).** `src/streaming.rs` now carries the canonical, versioned
  `Envelope` (`event_id` UUID dedup key, `schema_version` 1, `entity`
  `"care_pathway"`, `kind`, `pid`, `seq`, `actor`, `name`) and the
  `EventPublisher` trait, with an `InMemoryPublisher` ring buffer wired as
  the process-wide global — a pure refactor of the previous free
  functions. `occurred_at` / `data` are deferred to the outbox stage
  (Phase 2) per `agents/share/event-bus.md`; no new dependency added.
  `GET /api/care-pathways/events/recent` returns the frozen `EventView`
  projection (`{kind, pid, name, seq}`), **byte-identical** to the
  previous wire shape (the front-end recent-activity view depends on it).
  Added `publish_with_actor(kind, pid, name, actor)`; the CRUD/merge
  controller call sites now stamp the `actor` from the bearer token (the
  bare `publish` back-compat surface stays, actor `None`). Phases 2–3
  (transactional outbox → Fluvio) remain infra-gated roadmap. Un-gated
  tests: envelope Serde round-trip + `schema_version == 1`, `EventView`
  projects exactly `{kind, pid, name, seq}`, `InMemoryPublisher`
  publish→recent, `actor` populated/`None`, `seq` monotonic.

- **Blanket `/api/*` JWT enforcement (off by default).** A pure
  `auth::enforce(require_auth, path, headers, verifier)` decision plus an
  `axum::middleware::from_fn` layer wired unconditionally in `app.rs`
  `after_routes`. Gated per-request by `CARE_PATHWAY_REQUIRE_AUTH`
  (`auth::require_auth`, `OnceLock<bool>`; `1`/`true`/`yes`/`on` ⇒ on,
  anything else incl. unset ⇒ off). When on, every `/api/*` route needs a
  valid bearer token (`401` otherwise); the public paths `/_health`,
  `/_ping`, `/api-docs/openapi.json`, `/swagger-ui*` stay open. Default-off
  keeps existing behaviour and the DB-gated request suite green until an
  operator opts in. Un-gated `auth::tests` cover `parse_bool` and
  `enforce` (off/public/protected × no/valid/expired/tampered token); a
  `#[serial]` `#[ignore]` request test asserts `401` on `GET
  /api/care-pathways` and `200` on `GET /api-docs/openapi.json` with the
  flag set. Family contract: `agents/share/jwt-enforcement.md`.

### Changed

- **Validation failures now return `422 Unprocessable Entity`**
  (was `400`) for a blank `name`, on both create and update — the
  family convention (entity spec OQ-1 / T-2). Implemented as a shared
  controller `validate()` returning
  `Error::CustomError(StatusCode::UNPROCESSABLE_ENTITY, …)`; pinned
  by DB-free unit tests.

### Added

- **`identifiers` and `in_language` payload validation** in
  `src/validation.rs`: each `identifiers` entry is structurally checked
  against its `scheme` — a canonical 8-4-4-4-12 hex UUID for `Uuid`, the
  `10.<registrant>/<suffix>` shape for `Doi`, and non-blank for every
  other scheme — and each `in_language` entry is checked for BCP-47
  syntax. A malformed entry joins the existing single `422` (all
  problems reported together). Rejecting a malformed *deterministic*
  identifier (UUID / DOI) matters because a shared value short-circuits
  the matcher to `1.0`. Pinned by 6 new DB-free `validation` unit tests
  and the DB-gated request test
  `malformed_identifier_on_create_returns_422`.

- Request-level integration tests
  (`tests/requests/care_pathways.rs`, loco testing harness) covering
  all seven endpoints: create, blank-name `422` on create/update,
  get-by-pid `200`/`404`, list, `/match`, and a stored near-duplicate
  `/check-duplicates` round-trip. `#[ignore]`-gated — they need a
  PostgreSQL `DATABASE_URL`; run with `cargo test -- --ignored`.

- **Inaugural scaffold (v0.1.0).** loco.rs clinical care-pathway
  registry.
  - Generated via `loco new` (loco-rs 0.16) and stripped of the auth
    starter (auth is centralized in the authentication-service).
  - `care_pathways` table (`pid`, denormalised `name`, full
    `CarePathway` payload as JSONB `data`, `active`, soft-delete) +
    `sea-orm-migration` migrator.
  - CRUD controller: create / list / get / update / soft-delete, plus
    `POST /match` and `POST /check-duplicates`.
  - **Embeds `care-pathway-matcher` directly**: the API DTO *is*
    `care_pathway_matcher::CarePathway`, stored verbatim and matched
    with the canonical engine — no separate model or adapter.
  - DB-free tests (`tests/matching.rs`): matcher embedding + JSON
    storage round-trip. Green `cargo build`, clippy clean.

### Notes

- MVP scope is CRUD + matching. Search, streaming, audit, privacy,
  OpenAPI, and richer validation are tracked in spec §13.
